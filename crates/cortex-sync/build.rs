fn main() -> Result<(), Box<dyn std::error::Error>> {
    tonic_build::compile_protos("../cortex-db/proto/cortex.proto")?;
    println!("cargo:rerun-if-changed=../cortex-db/proto/cortex.proto");
    Ok(())
}
