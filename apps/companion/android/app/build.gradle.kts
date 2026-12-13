plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "com.fujimod.studio"
    compileSdk = 37
    defaultConfig {
        minSdk = 26
        targetSdk = 37
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        versionCode = 1
        versionName = "0.1"
    }
    buildFeatures { compose = true }
    sourceSets["main"].assets.directories.add(layout.buildDirectory.dir("studioAssets").get().asFile.path)
    sourceSets["main"].assets.directories.add(layout.buildDirectory.dir("illustrations").get().asFile.path)
}

// The preview application requires the debug core. The release AAR stays camera-only.
androidComponents.beforeVariants(androidComponents.selector().withBuildType("release")) { it.enable = false }

val studioPhotos = tasks.register<Sync>("studioPhotos") {
    from("../../../web/public/features/playback/img") { include { it.isDirectory || it.file.nameWithoutExtension.toIntOrNull() != null } }
    into(layout.buildDirectory.dir("studioAssets"))
}
val bodies = listOf("X70", "X100T", "X100VI", "X-T5").map { model ->
    tasks.register<Exec>("draw$model") {
        val image = file("../../../web/src/ui/camera-illustrations/$model.generated.svg")
        val output = layout.buildDirectory.file("illustrations/$model.png").get().asFile
        inputs.file(image)
        outputs.file(output)
        commandLine("mise", "exec", "resvg@0.51.0", "--", "resvg", "--export-area-drawing",
            "--zoom", "1.25", image, output)
    }
}
tasks.named("preBuild") { dependsOn(studioPhotos, bodies) }

dependencies {
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4:1.12.1")
    implementation(project(":"))
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.material3:material3:1.4.0")
    implementation("androidx.compose.ui:ui:1.12.1")
    implementation("androidx.compose.material:material-icons-core:1.7.8")
    implementation("androidx.lifecycle:lifecycle-viewmodel-ktx:2.11.0")
    implementation("com.google.zxing:core:3.5.3")
}
