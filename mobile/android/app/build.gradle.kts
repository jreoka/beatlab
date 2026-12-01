plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Release signing is read from environment variables (set as CI secrets) so no
// keystore is ever committed. Without them the release build falls back to the
// debug key, which is fine for sideloading.
val releaseKeystore = System.getenv("BEATLAB_KEYSTORE_FILE")

android {
    namespace = "com.beatlab.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.beatlab.app"
        minSdk = 24
        targetSdk = 35
        versionCode = (System.getenv("BEATLAB_VERSION_CODE") ?: "1").toInt()
        versionName = "0.3.0"
        buildConfigField("String", "SERVER_URL", "\"https://beatlab.dill.moe\"")
    }

    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("BEATLAB_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("BEATLAB_KEY_ALIAS")
                keyPassword = System.getenv("BEATLAB_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = if (releaseKeystore != null) signingConfigs.getByName("release")
                            else signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures {
        buildConfig = true
    }
}

dependencies {
    val media3 = "1.6.1"
    implementation("androidx.media3:media3-session:$media3")
    implementation("androidx.media3:media3-common:$media3")
    // AudioFocusRequestCompat / AudioManagerCompat (audio focus on API 24+).
    implementation("androidx.media:media:1.7.0")

    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.webkit:webkit:1.14.0")

    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("com.google.guava:guava:33.4.0-android")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
}
