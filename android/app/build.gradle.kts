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
        // Set with scripts/bump-version.sh. The version code follows it
        // (1.2.3 -> 10203), so that every release can update the one before.
        versionName = "0.3.0"
        versionCode = versionName!!.split(".").map(String::toInt).let { (major, minor, patch) -> major * 10000 + minor * 100 + patch }
        // The adb client's TLS library ships native code; phones and the x86 emulator are enough.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    // The release key comes from the environment, so that it never is in the
    // repository: ANDROLINX_KEYSTORE (path), ANDROLINX_KEYSTORE_PASSWORD,
    // ANDROLINX_KEY_ALIAS, ANDROLINX_KEY_PASSWORD. Without them the release
    // build is signed with the debug key of the machine that builds it.
    val releaseKeystore = System.getenv("ANDROLINX_KEYSTORE")?.takeIf { it.isNotEmpty() && file(it).exists() }
    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("ANDROLINX_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROLINX_KEY_ALIAS")
                keyPassword = System.getenv("ANDROLINX_KEY_PASSWORD") ?: System.getenv("ANDROLINX_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName(if (releaseKeystore != null) "release" else "debug")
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
