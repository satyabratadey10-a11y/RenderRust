plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("maven-publish")
}

val libVersion = (project.findProperty("VERSION_NAME") as? String)
    ?.removePrefix("v")
    ?: "0.1.0"

android {
    namespace = "com.renderrust"
    compileSdk = 35
    ndkVersion = "27.2.12479018"

    defaultConfig {
        minSdk = 33 // Android 13+
        consumerProguardFiles("consumer-rules.pro")

        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }

        externalNativeBuild {
            cmake {
                arguments += listOf(
                    "-DANDROID_PLATFORM=android-33",
                    "-DANDROID_STL=c++_shared"
                )
                cFlags += listOf("-O3")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
            version = "3.22.1"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    publishing {
        singleVariant("release") {
            withSourcesJar()
        }
    }
}

afterEvaluate {
    publishing {
        publications {
            create<MavenPublication>("release") {
                groupId = "com.github.satyabratadey10-a11y"
                artifactId = "RenderRust"
                version = libVersion
                from(components["release"])

                pom {
                    name.set("RenderRust")
                    description.set("High-speed pure-Rust GOP-parallel H.264 to faststart MP4 video renderer for Android 13+ (API 33+)")
                    url.set("https://github.com/satyabratadey10-a11y/RenderRust")
                    licenses {
                        license {
                            name.set("MIT License")
                            url.set("https://opensource.org/licenses/MIT")
                        }
                    }
                }
            }
        }
    }
}
