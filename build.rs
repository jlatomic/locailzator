use std::{env, path::Path};

fn main() {
    // Copia el fichero de configuración de los fuentes junto al ejecutable
    // (target/{debug,release}/localizator.conf) en cada compilación.
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out_dir = env::var("OUT_DIR").unwrap(); // target/<perfil>/build/<pkg>-<hash>/out

    let src = Path::new(&manifest_dir).join("localizator.conf");
    println!("cargo:rerun-if-changed={}", src.display());

    // Localiza el directorio del perfil (target/release o target/debug),
    // navegando hacia arriba desde OUT_DIR. Es robusto tanto si Cargo usa
    // build/<pkg>-<hash>/out como build/<pkg>/out.
    let dest = Path::new(&out_dir)
        .ancestors()
        .find(|p| {
            let name = p.file_name().and_then(|s| s.to_str());
            matches!(name, Some("release") | Some("debug"))
                && p.parent().is_some_and(|pp| pp.ends_with("target"))
        })
        .map(|p| p.join("localizator.conf"));

    let Some(dest) = dest else {
        println!("cargo:warning=No se pudo determinar el directorio destino de localizator.conf");
        return;
    };

    if !src.exists() {
        println!("cargo:warning=Falta {}/localizator.conf", manifest_dir);
        return;
    }

    match std::fs::copy(&src, &dest) {
        Ok(_) => {}
        Err(e) => println!("cargo:warning=No se pudo copiar localizator.conf: {e}"),
    }
}
