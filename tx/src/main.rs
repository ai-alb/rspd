//! rstx: text reader helper for rspdf. PP v6 (ONNX) through oar-ocr, CPU or DirectML GPU.
//! Usage: rstx.exe --models DIR [--size small|medium|tiny] [--device cpu|gpu] [--truth FILE] [--out DIR] IMAGE...
//! Page n = n-th image. With --truth: CER and words found per page (raw order and column order).
#[path = "../../src/export/ocr_order.rs"]
mod order;
mod score;

use oar_ocr::core::config::OrtSessionConfig;
use oar_ocr::oarocr::OAROCRBuilder;
use oar_ocr::utils::load_image;
use order::{reading_order, Line};
use std::path::{Path, PathBuf};
use std::time::Instant;

const MODELS_URL: &str = "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/";

struct Args {
    models: PathBuf,
    size: String,
    gpu: bool,
    truth: Option<PathBuf>,
    out: PathBuf,
    images: Vec<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        models: PathBuf::new(),
        size: "small".into(),
        gpu: false,
        truth: None,
        out: PathBuf::from("."),
        images: Vec::new(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--models" => a.models = PathBuf::from(val("--models")?),
            "--size" => a.size = val("--size")?,
            "--device" => match val("--device")?.as_str() {
                "cpu" => a.gpu = false,
                "gpu" => a.gpu = true,
                other => return Err(format!("--device: cpu or gpu, got '{other}'")),
            },
            "--truth" => a.truth = Some(PathBuf::from(val("--truth")?)),
            "--out" => a.out = PathBuf::from(val("--out")?),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            s => a.images.push(PathBuf::from(s)),
        }
    }
    if a.models.as_os_str().is_empty() || a.images.is_empty() {
        return Err("usage: rstx.exe --models DIR [--size small|medium|tiny] [--device cpu|gpu] [--truth FILE] [--out DIR] IMAGE...".into());
    }
    if !["tiny", "small", "medium"].contains(&a.size.as_str()) {
        return Err(format!("--size: tiny, small or medium, got '{}'", a.size));
    }
    Ok(a)
}

fn need(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let p = dir.join(name);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("missing {} (download: {MODELS_URL}{name})", p.display()))
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let a = parse_args()?;
    let dict = if a.size == "tiny" { "ppocrv6_tiny_dict.txt" } else { "ppocrv6_dict.txt" };
    let det = need(&a.models, &format!("pp-ocrv6_{}_det.onnx", a.size))?;
    let rec = need(&a.models, &format!("pp-ocrv6_{}_rec.onnx", a.size))?;
    let dict = need(&a.models, dict)?;
    std::fs::create_dir_all(&a.out)?;

    let truth = match &a.truth {
        Some(p) => Some(score::parse_truth(&std::fs::read_to_string(p)?)),
        None => None,
    };

    let mut builder = OAROCRBuilder::new(&det, &rec, &dict);
    if a.gpu {
        let cfg = OrtSessionConfig::auto();
        println!("providers tried: {:?}", cfg.get_execution_providers());
        builder = builder.ort_session(cfg).gpu_memory_budget(4usize * 1024 * 1024 * 1024);
    }
    let t = Instant::now();
    let engine = builder.build()?;
    println!("model {} {} built in {:.2} s", a.size, if a.gpu { "gpu" } else { "cpu" }, t.elapsed().as_secs_f64());

    let mut images = Vec::new();
    for p in &a.images {
        images.push(load_image(p)?);
    }
    // warm-up on the first page, not timed (model load, GPU kernels)
    engine.predict(&images[..1])?;

    let mut total = 0.0;
    for (n, img) in images.iter().enumerate() {
        let page = n + 1;
        let t = Instant::now();
        let res = engine.predict(std::slice::from_ref(img))?;
        let dt = t.elapsed().as_secs_f64();
        total += dt;

        // lines with text, in the library's own order (raw) and in column order
        let mut texts: Vec<String> = Vec::new();
        let mut boxes: Vec<Line> = Vec::new();
        for r in &res[0].text_regions {
            if let Some(tx) = &r.text {
                let b = &r.bounding_box;
                texts.push(tx.to_string());
                boxes.push(Line { x0: b.x_min(), y0: b.y_min(), x1: b.x_max(), y1: b.y_max() });
            }
        }
        let ord = reading_order(&boxes, img.width() as f32);
        let raw_text = texts.join("\n");
        let ord_text: String = ord.iter().map(|&i| texts[i].as_str()).collect::<Vec<_>>().join("\n");
        let mut dump = String::new();
        for (k, &i) in ord.iter().enumerate() {
            let b = &boxes[i];
            dump.push_str(&format!("{k}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{}\n", b.x0, b.y0, b.x1, b.y1, texts[i]));
        }
        std::fs::write(a.out.join(format!("out_p{page}_raw.txt")), &raw_text)?;
        std::fs::write(a.out.join(format!("out_p{page}.txt")), &ord_text)?;
        std::fs::write(a.out.join(format!("out_p{page}_boxes.txt")), &dump)?;

        let mut line = format!("page {page}: {dt:.2} s, {} lines", texts.len());
        if let Some(t) = truth.as_ref().and_then(|t| t.get(&page)) {
            let reference = score::norm(t);
            let raw = score::norm(&raw_text);
            let ordd = score::norm(&ord_text);
            line.push_str(&format!(
                ", CER raw {:.1} %, CER ordered {:.1} %, words found {:.1} %",
                score::cer(&raw, &reference) * 100.0,
                score::cer(&ordd, &reference) * 100.0,
                score::words_found(&ordd, &reference) * 100.0
            ));
        }
        println!("{line}");
        if let Some(t) = truth.as_ref().and_then(|t| t.get(&page)) {
            let miss = score::missed_words(&score::norm(&ord_text), &score::norm(t), 40);
            if !miss.is_empty() {
                println!("  missed: {}", miss.join(" "));
            }
        }
    }
    println!("total {:.2} s, avg {:.2} s/page", total, total / images.len() as f64);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
