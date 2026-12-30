plugins {
    id("com.android.application")
}

android {
    namespace = "app.atelier.android"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "app.atelier.android"
        minSdk = 26
        // From 37 the app has to ask for ACCESS_LOCAL_NETWORK before it reaches
        // a server on the local network.
        targetSdk = 36
        // The page offers an update by this number: ANDROID_APP_VERSION in
        // src/workbench/android-app.ts. Raise both whenever the app changes.
        versionCode = 5
        versionName = "5"
    }

    buildFeatures.buildConfig = true

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    testOptions.unitTests {
        isIncludeAndroidResources = true
        all { it.maxHeapSize = "1g" }
    }
}

dependencies {
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("androidx.core:core:1.17.0")
    implementation("androidx.webkit:webkit:1.18.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("androidx.test:core:1.7.0")
    testImplementation("org.robolectric:robolectric:4.18.1")
    // Android has its own; the tests that run without Robolectric need one.
    testImplementation("org.json:json:20261213")
}
