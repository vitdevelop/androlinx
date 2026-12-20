plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.androlinx"
    compileSdk = 35

    defaultConfig {
        applicationId = "dev.androlinx"
        minSdk = 31
        targetSdk = 35
        versionCode = 1
        versionName = "0.2.0"
        // The adb client's TLS library ships native code; phones and the x86 emulator are enough.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            // Sideloaded builds are signed with the debug key until a release key is configured.
            signingConfig = signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

dependencies {
    // Pull down to refresh.
    implementation("androidx.swiperefreshlayout:swiperefreshlayout:1.1.0")
    // adb client: lets the app start its helper through the phone's own Wireless debugging.
    implementation("com.github.MuntashirAkon:libadb-android:3.1.1")
    implementation("org.conscrypt:conscrypt-android:2.5.2")
    implementation("org.bouncycastle:bcprov-jdk15to18:1.78")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
