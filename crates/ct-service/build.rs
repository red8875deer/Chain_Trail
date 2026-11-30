// Rebuild when the build id changes: it is part of the version traces record (`app_version`).
fn main() {
    println!("cargo:rerun-if-env-changed=CT_BUILD_ID");
}
