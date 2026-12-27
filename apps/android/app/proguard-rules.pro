# Used only with -Pr3aktMinify=true. Shrinks unused library code and nothing else: names stay, no optimization
# (proguard-android.txt), because DJI SDK 4 loads encrypted code at run time that R8 cannot see.
-dontobfuscate
-keepattributes Signature,InnerClasses,EnclosingMethod,Exceptions,*Annotation*

# This app: its callbacks implement DJI types R8 cannot see. Includes the generated UniFFI bindings.
-keep class org.r3akt.uas.** { *; }

# JNA reads structures, callbacks and its own classes by reflection and from native code.
-keep class com.sun.jna.** { *; }
-dontwarn java.awt.**

# The DJI loader, DJI libraries and the libraries DJI's packed code calls (after DJI's sample rules).
-keep class com.cySdkyc.** { *; }
-keep class dji.** { *; }
-keep class com.dji.** { *; }
-keep class com.google.gson.** { *; }
-keep class com.lmax.disruptor.** { *; }
-keep class com.squareup.wire.** { *; }
-keep class com.vividsolutions.jts.** { *; }
-keep class okio.** { *; }
-keep class org.bouncycastle.** { *; }
-keep class org.greenrobot.eventbus.** { *; }
-keep class org.jboss.netty.buffer.** { *; }
-keep class org.reactivestreams.** { *; }

# The AndroidX and Kotlin parts DJI's packed code calls; its layouts keep the views they name.
-keep class androidx.activity.** { *; }
-keep class androidx.annotation.** { *; }
-keep class androidx.appcompat.app.** { *; }
-keep class androidx.collection.** { *; }
-keep class androidx.core.app.** { *; }
-keep class androidx.core.content.** { *; }
-keep class androidx.core.util.** { *; }
-keep class androidx.core.view.** { *; }
-keep class androidx.fragment.app.** { *; }
-keep class androidx.lifecycle.** { *; }
-keep class kotlin.* { *; }
-keep class kotlin.collections.CollectionsKt* { *; }
-keep class kotlin.jvm.** { *; }

# Not on the build path: DJI's types are in its packed code, the Java SE ones are not on Android.
-dontwarn dji.**
-dontwarn java.lang.management.**
-dontwarn javax.annotation.**
-dontwarn javax.naming.**
