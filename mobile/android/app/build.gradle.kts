plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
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
        compose = true
        buildConfig = true
    }
}

dependencies {
    val media3 = "1.6.1"
    implementation("androidx.media3:media3-exoplayer:$media3")
    implementation("androidx.media3:media3-session:$media3")
    implementation("androidx.media3:media3-datasource-okhttp:$media3")

    implementation(platform("androidx.compose:compose-bom:2025.04.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.core:core-ktx:1.16.0")

    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("io.coil-kt:coil-compose:2.7.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("com.google.guava:guava:33.4.0-android")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
}
