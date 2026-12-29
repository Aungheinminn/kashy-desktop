fn main() {
    for name in ["KASHY_API_BASE_URL", "KASHY_DESKTOP_CLIENT_ID", "KASHY_DESKTOP_CLIENT_SECRET"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    tauri_build::build()
}
