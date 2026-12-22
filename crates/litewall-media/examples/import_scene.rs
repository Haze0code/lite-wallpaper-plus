//! Imports a Wallpaper Engine scene made of one image with "foliage sway".
//! Usage: import_scene <workshop item folder> <output folder>
//! Writes `<title>.png` and its `.lwfx` sidecar; add the PNG in Lite Wallpaper.

use std::path::{Path, PathBuf};

use litewall_core::Json;

type Result<T> = std::result::Result<T, String>;

fn take<'a>(data: &'a [u8], at: &mut usize, len: usize) -> Result<&'a [u8]> {
    let end = at.checked_add(len).filter(|end| *end <= data.len());
    let end = end.ok_or("truncated scene.pkg")?;
    let slice = &data[*at..end];
    *at = end;
    Ok(slice)
}

fn u32_at(data: &[u8], at: &mut usize) -> Result<usize> {
    let bytes = take(data, at, 4)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}

fn text_at(data: &[u8], at: &mut usize) -> Result<String> {
    let len = u32_at(data, at)?;
    Ok(String::from_utf8_lossy(take(data, at, len)?).into_owned())
}

struct Package {
    data: Vec<u8>,
    entries: Vec<(String, usize, usize)>,
    base: usize,
}

impl Package {
    fn open(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut at = 0;
        if !text_at(&data, &mut at)?.starts_with("PKGV") {
            return Err("not a Wallpaper Engine package".into());
        }
        let count = u32_at(&data, &mut at)?;
        let mut entries = Vec::new();
        for _ in 0..count {
            let name = text_at(&data, &mut at)?;
            let offset = u32_at(&data, &mut at)?;
            let len = u32_at(&data, &mut at)?;
            entries.push((name, offset, len));
        }
        Ok(Self {
            data,
            entries,
            base: at,
        })
    }

    fn get(&self, name: &str) -> Result<&[u8]> {
        let (_, offset, len) = self
            .entries
            .iter()
            .find(|entry| entry.0 == name)
            .ok_or_else(|| format!("missing {name}"))?;
        let mut at = self.base + offset;
        take(&self.data, &mut at, *len)
    }

    fn json(&self, name: &str) -> Result<Json> {
        parse(self.get(name)?)
    }
}

fn parse(bytes: &[u8]) -> Result<Json> {
    let text = String::from_utf8_lossy(bytes);
    Json::parse(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}

fn first<'a>(json: &'a Json, key: &str) -> Option<&'a Json> {
    json.array_field(key)?.first()
}

/// Wallpaper Engine textures made from a PNG keep the original file inside.
fn embedded_png(tex: &[u8]) -> Result<&[u8]> {
    let start = tex
        .windows(8)
        .position(|window| window == b"\x89PNG\r\n\x1a\n")
        .filter(|start| *start >= 4)
        .ok_or("the scene texture is not stored as PNG")?;
    let mut at = start - 4;
    let len = u32_at(tex, &mut at)?;
    take(tex, &mut at, len)
}

fn run(item: &Path, out: &Path) -> Result<PathBuf> {
    let project = parse(&std::fs::read(item.join("project.json")).map_err(|e| e.to_string())?)?;
    if project
        .str_field("type")
        .map(str::to_ascii_lowercase)
        .as_deref()
        != Some("scene")
    {
        return Err("not a scene wallpaper".into());
    }
    let package = Package::open(&item.join("scene.pkg"))?;
    let scene = package.json(project.str_field("file").unwrap_or("scene.json"))?;
    let objects = scene
        .array_field("objects")
        .ok_or("scene without objects")?;
    if objects.len() != 1 {
        return Err("only single-image scenes are supported".into());
    }
    let object = &objects[0];
    let model = object
        .str_field("image")
        .ok_or("the scene object is not an image")?;
    let effects = object
        .array_field("effects")
        .ok_or("the image has no effect")?;
    if effects.len() != 1 || effects[0].str_field("file") != Some("effects/foliagesway/effect.json")
    {
        return Err("only the foliage sway effect is supported".into());
    }
    let pass = first(&effects[0], "passes").ok_or("effect without pass")?;
    if pass
        .get("combos")
        .and_then(Json::as_object)
        .is_some_and(|combos| !combos.is_empty())
    {
        return Err("this variant of foliage sway is not supported".into());
    }
    let values = pass
        .get("constantshadervalues")
        .ok_or("effect without values")?;
    let value = |key: &str, default: f64| values.num_field(key).unwrap_or(default);
    let friction: Vec<f64> = values
        .str_field("friction")
        .unwrap_or("2 2")
        .split_whitespace()
        .filter_map(|part| part.parse().ok())
        .collect();
    if friction.len() != 2 {
        return Err("unreadable friction value".into());
    }

    let material = package.json(model)?;
    let material = material
        .str_field("material")
        .ok_or("model without material")?;
    let material = package.json(material)?;
    let texture = first(&material, "passes")
        .and_then(|pass| first(pass, "textures"))
        .and_then(Json::as_str)
        .ok_or("material without texture")?;
    let tex = package.get(&format!("materials/{texture}.tex"))?;
    let png = embedded_png(tex)?;

    // <steamapps>/workshop/content/431960/<id>
    let noise = item
        .ancestors()
        .nth(4)
        .ok_or("unexpected workshop folder layout")?
        .join("common/wallpaper_engine/assets/materials/util/noise.png");
    if !noise.is_file() {
        return Err(format!(
            "missing Wallpaper Engine asset {}",
            noise.display()
        ));
    }

    let title: String = project
        .str_field("title")
        .unwrap_or("scene")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let image = out.join(format!("{}.png", title.trim()));
    let sidecar = litewall_media::scene::sidecar_path(&image);
    let mut effect = Json::object();
    effect
        .set("effect", "foliagesway")
        .set("speed", value("speeduv", 5.0))
        .set("strength", value("strengthuv", 0.3))
        .set("friction_x", friction[0])
        .set("friction_y", friction[1])
        .set("scale", value("scale", 0.05))
        .set("ratio", value("ratio", 0.3))
        .set("noise", noise.to_string_lossy().replace('\\', "/"));
    std::fs::write(&image, png).map_err(|e| e.to_string())?;
    std::fs::write(sidecar, effect.dump()).map_err(|e| e.to_string())?;
    Ok(image)
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [item, out] = args.as_slice() else {
        eprintln!("usage: import_scene <workshop item folder> <output folder>");
        std::process::exit(2);
    };
    match run(item, out) {
        Ok(image) => println!("{}", image.display()),
        Err(error) => {
            eprintln!("import failed: {error}");
            std::process::exit(1);
        }
    }
}
