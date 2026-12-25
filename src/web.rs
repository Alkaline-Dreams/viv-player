//! Reading from the web, with the client that Windows has built in.

use std::time::Duration;

pub struct Reply {
    pub status: u16,
    /// How long the server asked to be left alone.
    pub retry_after: Option<Duration>,
    pub body: Vec<u8>,
}

/// Escape text for use as a value in an address.
pub fn escape(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Blocking: get `path` from `host` over HTTPS. `client` says who is asking.
#[cfg(windows)]
pub fn get(host: &str, path: &str, client: &str) -> anyhow::Result<Reply> {
    use std::ffi::c_void;

    use windows::{
        Win32::Networking::WinHttp::{
            INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
            WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RETRY_AFTER, WINHTTP_QUERY_STATUS_CODE,
            WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
            WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
            WinHttpSetTimeouts,
        },
        core::{Error, HSTRING, PCWSTR, w},
    };

    /// No reply worth reading is larger.
    const MAX_BODY: usize = 8 * 1024 * 1024;
    const PATIENCE_MS: i32 = 10_000;

    struct Handle(*mut c_void);
    impl Handle {
        fn new(raw: *mut c_void) -> anyhow::Result<Self> {
            if raw.is_null() {
                return Err(Error::from_thread().into());
            }
            Ok(Self(raw))
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: made by WinHTTP, and closed only here.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    // SAFETY: the handles and buffers outlive the calls they're given to, and
    // each buffer's size is passed along with it.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            &HSTRING::from(client),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(
            session.0,
            PATIENCE_MS,
            PATIENCE_MS,
            PATIENCE_MS,
            PATIENCE_MS,
        )?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            &HSTRING::from(host),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let number = |header: u32| {
            let mut value = 0u32;
            let mut size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                header | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut value).cast()),
                &raw mut size,
                std::ptr::null_mut(),
            )
            .map(|()| value)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE)?;
        // Windows won't give this one as a number. It's short, or a date.
        let mut text = [0u16; 64];
        let mut size = size_of_val(&text) as u32;
        let retry_after = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_RETRY_AFTER,
            PCWSTR::null(),
            Some(text.as_mut_ptr().cast()),
            &raw mut size,
            std::ptr::null_mut(),
        )
        .ok()
        .and_then(|()| {
            let text = String::from_utf16_lossy(&text[..size as usize / 2]);
            text.trim().parse().ok().map(Duration::from_secs)
        });

        let mut body = Vec::new();
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &raw mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            anyhow::ensure!(body.len() <= MAX_BODY, "the reply is too large");
        }
        Ok(Reply {
            status: status as u16,
            retry_after,
            body,
        })
    }
}

#[cfg(not(windows))]
pub fn get(host: &str, path: &str, client: &str) -> anyhow::Result<Reply> {
    use std::io::Read as _;

    const MAX_BODY: usize = 8 * 1024 * 1024;
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let url = format!("https://{host}{path}");
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(tls)
        .user_agent(client)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent.get(&url).call()?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_secs);

    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take((MAX_BODY + 1) as u64)
        .read_to_end(&mut body)?;
    anyhow::ensure!(body.len() <= MAX_BODY, "the reply is too large");
    Ok(Reply {
        status,
        retry_after,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::{escape, get};

    #[test]
    #[ignore = "uses the network"]
    fn an_unreachable_server_is_an_error() {
        assert!(get("nothing.invalid", "/", "test").is_err());
    }

    #[test]
    fn escapes_what_an_address_cannot_hold() {
        assert_eq!(escape("Hey-you_1.~"), "Hey-you_1.~");
        assert_eq!(escape("A&B = é?"), "A%26B%20%3D%20%C3%A9%3F");
    }
}
