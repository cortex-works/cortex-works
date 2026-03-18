fn main() -> Result<(), Box<dyn std::error::Error>> {
    tonic_build::compile_protos("proto/cortex.proto")?;
    println!("cargo:rerun-if-changed=proto/cortex.proto");
    Ok(())
}
