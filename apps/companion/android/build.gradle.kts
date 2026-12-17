// Gradle's embedded Kotlin pins annotations 13 on the plugin classpath.
// Android Gradle Plugin 9.2.1 requires 23. Keep this out of app dependencies.
buildscript {
    configurations.classpath { resolutionStrategy.force("org.jetbrains:annotations:23.0.0") }
}

plugins {
    id("com.android.library") version "9.2.1"
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.21" apply false

}

val generateBindings = tasks.register<Exec>("generateBindings") {
    workingDir("../core")
    commandLine("mise", "exec", "--", "cargo", "run", "--locked", "--features", "facet_typegen", "--bin", "generate", "--", "kotlin")
    inputs.files(fileTree("../core/src"), file("../core/Cargo.lock"), file("../core/Cargo.toml"),
        file("../core/build.rs"), file("../core/companion.proto"))
    outputs.dir(layout.buildDirectory.dir("generated/crux"))
}
tasks.named("preBuild") { dependsOn(generateBindings) }

val ndkRelease = "29.0.14206865"
// Linux CI uses an x86_64 emulator. Keep the release library on arm64.
val emulatorX64 = providers.gradleProperty("emulatorX64").isPresent
fun rustArch(studio: Boolean) = if (studio && emulatorX64) "x86_64" else "aarch64"
val output = layout.buildDirectory.dir("rust")
val nativeArgs = listOf(
    "mise", "exec", "--", "cargo", "rustc", "--locked", "--lib",
    "--features", "jvm", "--crate-type", "cdylib", "--target-dir", output.get().asFile.path
)

// Cargo checks its own dependency graph, including path dependencies outside this module.
val hostCore = tasks.register<Exec>("hostCore") {
    workingDir("../core")
    commandLine(nativeArgs + listOf("--features", "studio"))
}

fun deviceCore(studio: Boolean) = tasks.register<Exec>(if (studio) "studioCore" else "deviceCore") {
    workingDir("../core")
    val arch = rustArch(studio)
    commandLine(nativeArgs + listOf("--target", "$arch-linux-android") +
        if (studio) listOf("--features", "studio") else listOf("--release"))
    doFirst {
        val sdk = checkNotNull(System.getenv("ANDROID_HOME")) { "Set ANDROID_HOME" }
        val bin = file("$sdk/ndk/$ndkRelease/toolchains/llvm/prebuilt").listFiles()
            ?.single { it.isDirectory }?.resolve("bin") ?: error("Install NDK $ndkRelease")
        environment("CARGO_TARGET_${arch.uppercase()}_LINUX_ANDROID_LINKER", bin.resolve("$arch-linux-android26-clang"))
    }
}

abstract class PackageCore : DefaultTask() {
    @get:InputFile abstract val library: RegularFileProperty
    @get:Input abstract val abi: Property<String>
    @get:OutputDirectory abstract val directory: DirectoryProperty

    @TaskAction fun copyLibrary() {
        val source = library.get().asFile
        source.copyTo(directory.file(abi.get() + "/" + source.name).get().asFile, overwrite = true)
    }
}

val studioCore = deviceCore(true)
val releaseCore = deviceCore(false)
androidComponents.onVariants { variant ->
    val studio = variant.buildType == "debug"
    val profile = if (studio) "debug" else "release"
    val native = tasks.register<PackageCore>("packageCore_" + variant.name) {
        dependsOn(if (studio) studioCore else releaseCore)
        val arch = rustArch(studio)
        abi.set(if (arch == "aarch64") "arm64-v8a" else arch)
        directory.set(layout.buildDirectory.dir("jni/${variant.name}/$arch"))
        library.set(output.map { it.file("$arch-linux-android/$profile/libfujimod_companion.so") })
    }
    variant.sources.jniLibs?.addGeneratedSourceDirectory(native, PackageCore::directory)
}

extensions.configure<com.android.build.api.dsl.LibraryExtension> {
    namespace = "com.fujimod.companion"
    compileSdk = 37
    ndkVersion = ndkRelease
    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }
    sourceSets["main"].kotlin.directories.add(layout.buildDirectory.dir("generated/crux").get().asFile.path)
}

tasks.withType<Test>().configureEach {
    dependsOn(hostCore)
    // A Rust-only change must invalidate the JVM test even if classes are unchanged.
    inputs.file(output.map { it.file("debug/" + System.mapLibraryName("fujimod_companion")) })
    systemProperty("java.library.path", output.get().dir("debug").asFile.path)
}

dependencies {

    testImplementation("junit:junit:4.13.2")
}
