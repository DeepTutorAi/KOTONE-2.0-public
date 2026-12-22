use std::path::Path;

fn main() {
    tauri_build::build();

    // --- Build-time asset validation ---
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent().unwrap_or(manifest_dir);
    let assets_dir = workspace_root.join("assets");
    let icons_dir = manifest_dir.join("icons");

    // Validate required app icon (.ico) — must fail release builds
    let ico_path = icons_dir.join("icon.ico");
    if !ico_path.exists() {
        panic!(
            "RELEASE BLOCKER: Application icon not found at {}. \
             Place kotone_app.ico at src-tauri/icons/icon.ico",
            ico_path.display()
        );
    }
    println!("cargo:warning=Validated app icon: {}", ico_path.display());

    // Validate 32x32 PNG (required for Windows taskbar/alt-tab)
    let png32 = icons_dir.join("32x32.png");
    if !png32.exists() {
        panic!(
            "RELEASE BLOCKER: 32x32 app icon not found at {}",
            png32.display()
        );
    }

    // Validate Kotone artwork files (warn only — non-critical for build)
    let artwork_files = [
        "kotone_app.png",
        "kotone_dashboard_portrait.png",
        "kotone_empty_no_game.png",
        "kotone_local_ai_setup_background.png",
        "kotone_model_installing.png",
        "kotone_setup_welcome_1920x1080.png",
        "kotone_splash_1920x1080.png",
        "kotone_status_error.png",
        "kotone_status_idle.png",
        "kotone_status_scanning.png",
        "kotone_status_success.png",
        "kotone_status_translating.png",
    ];

    let mut missing_artwork = Vec::new();
    let mut zero_size_artwork = Vec::new();
    let mut invalid_artwork = Vec::new();
    for filename in &artwork_files {
        let path = assets_dir.join(filename);
        if path.exists() {
            // Validate file is non-zero
            let metadata = match std::fs::metadata(&path) {
                Ok(m) => m,
                Err(_) => {
                    invalid_artwork.push(*filename);
                    continue;
                }
            };
            if metadata.len() == 0 {
                zero_size_artwork.push(*filename);
                println!(
                    "cargo:warning=WARNING: Zero-size artwork: {}",
                    path.display()
                );
            } else {
                // Decode validation: read header bytes to confirm it's a valid PNG
                if let Ok(data) = std::fs::read(&path) {
                    if data.len() >= 8 && data[0] == 0x89 && &data[1..4] == b"PNG" {
                        println!(
                            "cargo:warning=Found artwork (valid PNG): {}",
                            path.display()
                        );
                    } else {
                        println!(
                            "cargo:warning=WARNING: Artwork may not be valid PNG: {}",
                            path.display()
                        );
                        invalid_artwork.push(*filename);
                    }
                }
            }
        } else {
            missing_artwork.push(filename);
        }
    }

    if !missing_artwork.is_empty() {
        println!(
            "cargo:warning=WARNING: Missing artwork files (non-critical, will use fallback): {:?}",
            missing_artwork
        );
    }
    if !zero_size_artwork.is_empty() {
        println!(
            "cargo:warning=WARNING: Zero-size artwork files (will show fallback): {:?}",
            zero_size_artwork
        );
    }
    if !invalid_artwork.is_empty() {
        println!(
            "cargo:warning=WARNING: Invalid/undecodable artwork files (will show fallback): {:?}",
            invalid_artwork
        );
    }

    // Validate manifest.json
    let manifest_path = assets_dir.join("manifest.json");
    if manifest_path.exists() {
        println!(
            "cargo:warning=Found asset manifest: {}",
            manifest_path.display()
        );
    } else {
        println!(
            "cargo:warning=WARNING: Asset manifest not found at {}",
            manifest_path.display()
        );
    }

    // Validate no path escapes
    for filename in &artwork_files {
        let path = assets_dir.join(filename);
        if let Ok(canonical) = path.canonicalize() {
            let canonical_assets = assets_dir
                .canonicalize()
                .unwrap_or_else(|_| assets_dir.to_path_buf());
            if !canonical.starts_with(&canonical_assets) {
                panic!(
                    "SECURITY: Artwork path escapes assets directory: {}",
                    filename
                );
            }
        }
    }

    // Validate .ico file has valid magic bytes
    if let Ok(data) = std::fs::read(&ico_path) {
        if data.len() < 6 {
            panic!("Invalid .ico file (too small): {}", ico_path.display());
        }
        // ICO magic: 00 00 01 00
        if data[0] != 0x00 || data[1] != 0x00 || data[2] != 0x01 || data[3] != 0x00 {
            panic!(
                "Invalid .ico file (bad magic bytes): {}. Expected ICO format.",
                ico_path.display()
            );
        }
        let image_count = u16::from_le_bytes([data[4], data[5]]);
        if image_count == 0 {
            panic!("Invalid .ico file (no images): {}", ico_path.display());
        }
        println!(
            "cargo:warning=.ico validated: {} images in icon",
            image_count
        );
    }

    println!("cargo:warning=Build-time asset validation complete.");
}
