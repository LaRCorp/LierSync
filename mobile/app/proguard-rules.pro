# Keep JNI native bridge methods and classes intact under R8
-keep class org.larevole.liersync.nativebridge.** { *; }
-keepclasseswithmembers class org.larevole.liersync.nativebridge.LierSyncNative {
    native <methods>;
}

# Keep Android entry points referenced by AndroidManifest.xml
-keep class org.larevole.liersync.ui.** { *; }
-keep class org.larevole.liersync.service.** { *; }

# Keep ZXing & Kotlin coroutines metadata
-keep class com.google.zxing.** { *; }
-dontwarn com.google.zxing.**
