// Text from a document: an attachment, or a file find_my_files returned. Like
// Tools.documentText in app/main.swift: plain text, PDF (scans too, read from the page images),
// Word, OpenDocument, RTF, web pages, and spreadsheets (sheets.rs).
// macOS reads PDF with PDFKit and Word/RTF with the system's own converter (textutil); other
// systems read Word and OpenDocument themselves (they are zip files of XML) and PDF with
// pdftotext when it is installed.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use crate::proc::no_window;

pub fn text(p: &Path) -> Result<String, String> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let text = match ext.as_str() {
        "pdf" => {
            let t = pdf(p)?;
            if t.trim().chars().filter(|c| c.is_alphanumeric()).count() >= 20 { t } else {
                // No text layer: a scan. Read the page pictures instead (on this computer).
                let o = ocr_pdf(p)?;
                if o.trim().is_empty() { return Err("This PDF is a scan, and no text could be read from it.".into()); }
                format!("(This PDF is a scan; its text was read from the page images, so check numbers that matter.)\n{o}")
            }
        }
        "xlsx" | "xlsm" => crate::sheets::xlsx(p)?,
        "ods" => crate::sheets::ods(p)?,
        "numbers" => crate::sheets::numbers(p)?,
        "xls" => {
            return Err("Old Excel files (.xls) can't be read yet. Open it in Excel or Numbers and save it as .xlsx or CSV.".into());
        }
        "docx" | "odt" if !cfg!(target_os = "macos") => zipped_xml(p, &ext)?,
        "doc" | "docx" | "rtf" | "rtfd" | "odt" | "html" | "htm" | "webarchive" if cfg!(target_os = "macos") => {
            output("/usr/bin/textutil", &["-convert", "txt", "-stdout"], p)?
        }
        "html" | "htm" => strip_tags(&plain(p)?),
        "doc" | "rtf" | "rtfd" | "webarchive" => {
            return Err("This kind of document can't be read here yet. Save it as .docx, PDF or plain text and try again.".into());
        }
        _ => plain(p)?,
    };
    Ok(text)
}

fn plain(p: &Path) -> Result<String, String> {
    let data = std::fs::read(p).map_err(|e| e.to_string())?;
    // A zero byte near the start means a binary file (an image, a program), not text.
    if data.iter().take(8000).any(|&c| c == 0) { return Err("Could not read this file as text.".into()); }
    // Not UTF-8: read it as Latin-1, as the Mac app does.
    Ok(String::from_utf8(data).unwrap_or_else(|e| e.into_bytes().iter().map(|&c| c as char).collect()))
}

fn pdf(p: &Path) -> Result<String, String> {
    if cfg!(target_os = "macos") {
        // PDFKit through the system's own script runner; the path goes in as an argument.
        let js = "function run(a){ObjC.import('PDFKit');const d=$.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(a[0]));\
                  if(!d||d.isNil())throw new Error('Could not open the PDF.');const s=d.string;return (s&&!s.isNil())?s.js:'';}";
        let out = no_window(&mut Command::new("/usr/bin/osascript")).args(["-l", "JavaScript", "-e", js]).arg(p)
            .stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        if !out.status.success() { return Err("Could not open the PDF.".into()); }
        return Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string());
    }
    let out = no_window(&mut Command::new("pdftotext")).arg("-layout").arg(p).arg("-").stdin(Stdio::null()).output()
        .map_err(|_| "Reading PDF here needs pdftotext (the poppler-utils package). Install it, or attach the text instead.".to_string())?;
    if !out.status.success() { return Err("Could not open the PDF.".into()); }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Text from a scanned PDF, read from its page images on this computer: Apple's Vision on a Mac
/// (the same text recognition as Live Text); elsewhere pdftoppm and tesseract when installed.
/// Up to 30 pages.
fn ocr_pdf(p: &Path) -> Result<String, String> {
    if cfg!(target_os = "macos") {
        // Each page as a picture, its words read by Vision, then put back into rows by where they
        // sit on the page, so a statement line keeps its date, description and amount together.
        let js = r#"function run(a){ObjC.import('PDFKit');ObjC.import('Vision');ObjC.import('AppKit');
const d=$.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(a[0]));if(!d||d.isNil())throw new Error('Could not open the PDF.');
const out=[];const n=Math.min(d.pageCount,30);
for(let i=0;i<n;i++){const pg=d.pageAtIndex(i);const b=pg.boundsForBox(0);const s=3;
const img=pg.thumbnailOfSizeForBox($.NSMakeSize(b.size.width*s,b.size.height*s),0);
const cg=img.CGImageForProposedRectContextHints($(),$(),$());
const req=$.VNRecognizeTextRequest.alloc.init;req.recognitionLevel=0;req.usesLanguageCorrection=false;
const h=$.VNImageRequestHandler.alloc.initWithCGImageOptions(cg,$.NSDictionary.dictionary);h.performRequestsError($([req]),$());
const r=req.results;const bits=[];
for(let k=0;k<r.count;k++){const o=r.objectAtIndex(k);const c=o.topCandidates(1);if(!c.count)continue;const bb=o.boundingBox;
bits.push({t:c.objectAtIndex(0).string.js,x:bb.origin.x,y:bb.origin.y+bb.size.height/2,h:bb.size.height});}
bits.sort((p,q)=>q.y-p.y);const rows=[];
for(const w of bits){const row=rows.find(r=>Math.abs(r.y-w.y)<Math.min(r.h,w.h)*0.6);if(row)row.w.push(w);else rows.push({y:w.y,h:w.h,w:[w]});}
out.push(rows.map(r=>r.w.sort((p,q)=>p.x-q.x).map(w=>w.t).join('   ')).join('\n'));}
return out.join('\n\n');}"#;
        let out = no_window(&mut Command::new("/usr/bin/osascript")).args(["-l", "JavaScript", "-e", js]).arg(p)
            .stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| e.to_string())?;
        if !out.status.success() { return Err("This PDF is a scan, and its pages couldn't be read.".into()); }
        return Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string());
    }
    let none = "This PDF is a scan (it has no text layer). Reading scans here needs tesseract and pdftoppm (the tesseract-ocr and poppler-utils packages).";
    let dir = std::env::temp_dir().join(format!("swper-ocr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let pages = no_window(&mut Command::new("pdftoppm")).args(["-r", "200", "-l", "30", "-png"]).arg(p).arg(dir.join("page"))
        .stdin(Stdio::null()).stderr(Stdio::null()).status();
    if !matches!(pages, Ok(s) if s.success()) { let _ = std::fs::remove_dir_all(&dir); return Err(none.into()); }
    let mut imgs: Vec<_> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    imgs.sort();
    let mut text = Vec::new();
    for img in imgs {
        match no_window(&mut Command::new("tesseract")).arg(&img).arg("-").stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Ok(o) if o.status.success() => text.push(String::from_utf8_lossy(&o.stdout).trim().to_string()),
            _ => { let _ = std::fs::remove_dir_all(&dir); return Err(none.into()); }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(text.join("\n\n"))
}

fn output(exe: &str, args: &[&str], p: &Path) -> Result<String, String> {
    let out = no_window(&mut Command::new(exe)).args(args).arg(p).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err("Could not read this document.".into()); }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Word (.docx) and OpenDocument (.odt) are zip files; the text is in one XML part.
fn zipped_xml(p: &Path, ext: &str) -> Result<String, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "Could not open this document.".to_string())?;
    let part = if ext == "docx" { "word/document.xml" } else { "content.xml" };
    let mut entry = z.by_name(part).map_err(|_| "Could not find the text in this document.".to_string())?;
    if entry.size() > 100_000_000 { return Err("That document is too large to read.".into()); }
    let mut xml = String::new();
    entry.read_to_string(&mut xml).map_err(|_| "Could not read this document.".to_string())?;
    // Paragraphs, line breaks and tabs become text; every other tag goes.
    let xml = xml.replace("</w:p>", "\n").replace("<w:br/>", "\n").replace("<w:tab/>", "\t")
        .replace("</text:p>", "\n").replace("</text:h>", "\n").replace("<text:line-break/>", "\n").replace("<text:tab/>", "\t");
    Ok(strip_tags(&xml))
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len() / 2);
    let mut in_tag = false;
    for c in s.chars() {
        match c { '<' => in_tag = true, '>' if in_tag => in_tag = false, _ if !in_tag => out.push(c), _ => {} }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&nbsp;", " ").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_word_text_and_refuses_binary() {
        let dir = std::env::temp_dir().join(format!("swper-docs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let docx = dir.join("a.docx");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&docx).unwrap());
        z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"<w:document><w:body><w:p><w:r><w:t>Hello &amp; welcome</w:t></w:r></w:p><w:p><w:r><w:t>Line two</w:t></w:r></w:p></w:body></w:document>").unwrap();
        z.finish().unwrap();
        let t = text(&docx).unwrap();
        assert!(t.contains("Hello & welcome") && t.contains("Line two"), "{t}");
        let bin = dir.join("b.dat");
        std::fs::write(&bin, [0u8, 1, 2, 3, 0, 5]).unwrap();
        assert!(text(&bin).is_err());
        assert!(text(&dir.join("c.xlsx")).is_err(), "a missing spreadsheet is an error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod mac_tests {
    #[test]
    fn reads_a_pdf_when_one_is_given() {
        // SWPER_TEST_PDF: a PDF with a text layer (skipped when unset).
        let Ok(p) = std::env::var("SWPER_TEST_PDF") else { return };
        let t = super::text(std::path::Path::new(&p)).unwrap();
        assert!(t.contains("Boiler"), "{t}");
    }

    #[test]
    fn reads_a_scanned_pdf() {
        // SWPER_TEST_SCAN: a PDF that is only a picture of a statement with a -129.95 line (skipped when unset).
        let Ok(p) = std::env::var("SWPER_TEST_SCAN") else { return };
        let t = super::text(std::path::Path::new(&p)).unwrap();
        assert!(t.starts_with("(This PDF is a scan") && t.contains("129.95") && t.to_uppercase().contains("TRAILHEAD"), "{t}");
    }
}
