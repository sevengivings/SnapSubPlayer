# Keep native bridge entrypoints
-keep class com.snapsub.android.nativebridge.** { *; }
-keepclasseswithmembernames class * {
    native <methods>;
}
