# Keep gpui-mobile JNI bridge classes and native callbacks intact.
-keep class dev.gpui.mobile.** { *; }
-keepclassmembers class dev.gpui.mobile.** {
    native <methods>;
}
