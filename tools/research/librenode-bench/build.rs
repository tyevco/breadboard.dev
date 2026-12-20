// Links librenode (Renode 1.17.1's DNNE native interface) into `inproc` only,
// so the `tcp` binary never maps it or starts CoreCLR.
fn main() {
    let root = std::env::var("RENODE_1171").unwrap_or_else(|_| {
        format!("{}/.local/opt/renode-1.17.1", std::env::var("HOME").unwrap_or_default())
    });
    let dir = format!("{root}/platform-lib/linux-x64");
    println!("cargo:rerun-if-env-changed=RENODE_1171");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-link-arg-bin=inproc=-L{dir}");
    println!("cargo:rustc-link-arg-bin=inproc=-Wl,--no-as-needed");
    println!("cargo:rustc-link-arg-bin=inproc=-lrenode");
    // librenode.so imports libstdc++ symbols but does not declare it NEEDED.
    println!("cargo:rustc-link-arg-bin=inproc=-lstdc++");
    println!("cargo:rustc-link-arg-bin=inproc=-Wl,--as-needed");
    println!("cargo:rustc-link-arg-bin=inproc=-Wl,-rpath,{dir}");
}
