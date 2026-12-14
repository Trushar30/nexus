# android

Phone and Android TV apps (Kotlin + Jetpack Compose, `design/Tokens.kt`).
They will load `nexus-core` as a native library through the UniFFI bindings described in
`core/src/ffi.rs` (build with `cargo ndk -t arm64-v8a`). Not started in Phase 1.
