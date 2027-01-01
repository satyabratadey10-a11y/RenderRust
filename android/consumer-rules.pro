# Keep RenderRust Kotlin entry point and JNI native method signatures intact under R8/ProGuard
-keep class com.renderrust.RenderRust { *; }
-keep class com.renderrust.RenderRust$* { *; }
