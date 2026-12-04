// Throwaway spike inspector: parse a .wasm with wasmi and dump its import /
// export surface. A successful parse proves the module uses no proposal wasmi
// lacks (notably Wasm-EH). Usage: cargo run -p forge --example wasm_inspect -- <file.wasm>
use wasmi::{Engine, Module};

fn main() {
  let path = std::env::args().nth(1).expect("usage: wasm_inspect <file.wasm>");
  let bytes = std::fs::read(&path).expect("read wasm file");
  let engine = Engine::default();
  match Module::new(&engine, &bytes[..]) {
    Ok(m) => {
      println!("PARSED OK by wasmi ({} bytes) - no unsupported proposals\n", bytes.len());
      let mut imports: Vec<String> =
        m.imports().map(|i| format!("{:<10} {}::{}", extern_kind(&i.ty()), i.module(), i.name())).collect();
      imports.sort();
      println!("== {} imports ==", imports.len());
      for i in &imports {
        println!("  {i}");
      }
      let mut exports: Vec<String> =
        m.exports().map(|e| format!("{:<10} {}", extern_kind(&e.ty()), e.name())).collect();
      exports.sort();
      println!("\n== {} exports ==", exports.len());
      for e in &exports {
        println!("  {e}");
      }
    }
    Err(e) => println!("PARSE FAILED (unsupported proposal / Wasm-EH?):\n{e}"),
  }
}

fn extern_kind(ty: &wasmi::ExternType) -> &'static str {
  match ty {
    wasmi::ExternType::Func(_) => "func",
    wasmi::ExternType::Global(_) => "global",
    wasmi::ExternType::Table(_) => "table",
    wasmi::ExternType::Memory(_) => "memory",
  }
}
