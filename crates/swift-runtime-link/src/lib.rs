//! Linker search paths for the Swift runtime on macOS.
//!
//! apple-cf builds a static Swift bridge whose objects autolink the Swift
//! runtime: `swiftCore` and friends, which the macOS SDK ships as text stubs,
//! and the static `swiftCompatibility*` libraries, which only the Swift
//! toolchain ships. A linker other than `swiftc` searches neither directory.
//! apple-cf adds the Xcode.app toolchain directory, which does not exist when
//! the developer directory is the Command Line Tools.
//!
//! Every crate that depends on apple-cf also depends on this crate, so every
//! binary that links the bridge gets both directories from this crate's build
//! script. The crate has no code.
