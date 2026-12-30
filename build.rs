fn main() {
    println!("cargo:rerun-if-changed=windows/app.rc");
    println!("cargo:rerun-if-changed=windows/app.ico");
    embed_resource::compile(
        "windows/app.rc",
        embed_resource::ParamsIncludeDirs(["windows"]),
    )
    .manifest_required()
    .expect("failed to compile Shelldon's Windows icon resource");
}
