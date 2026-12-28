//! Embeds the icon and the manifest. Cross builds use the target's `windres`.
fn main() {
    println!("cargo:rerun-if-changed=resources");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        embed_resource::compile("resources/fastmoji.rc", embed_resource::NONE)
            .manifest_required()
            .expect("the resource compiler works");
    }
}
