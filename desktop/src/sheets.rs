// Spreadsheets as text: Excel (.xlsx), OpenDocument (.ods) and, on a Mac with Numbers, Apple
// Numbers. Each sheet becomes a heading and CSV-style rows, with dates written as dates (a card
// statement in Excel stores 15 March as the number 46461). Read-only: Numbers files are exported
// to a temporary .xlsx in swper's own temp folder, and the person's file is never saved.

use regex::Regex;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

const MAX_CELLS: usize = 200_000;

fn re(p: &str) -> Regex { Regex::new(p).unwrap() }
static CELL: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)<c\b([^>]*?)(?:/>|>(.*?)</c>)"#));
static ROW: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)<row\b[^>]*?(?:/>|>(.*?)</row>)"#));
static ATTR: LazyLock<Regex> = LazyLock::new(|| re(r#"([\w:.-]+)="([^"]*)""#));
static V: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<v>(.*?)</v>"));
static T: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<t\b[^>]*>(.*?)</t>"));
static SI: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<si\b[^>]*>(.*?)</si>"));

fn attrs(s: &str) -> HashMap<String, String> {
    ATTR.captures_iter(s).map(|c| (c[1].to_string(), unxml(&c[2]))).collect()
}

fn unxml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#10;", "\n").replace("&amp;", "&")
}

fn part(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut e = z.by_name(name).ok()?;
    if e.size() > 200_000_000 { return None; }
    let mut s = String::new();
    e.read_to_string(&mut s).ok()?;
    Some(s)
}

fn csv_field(s: &str) -> String {
    let s = s.trim();
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// "B12" → column 1 (zero-based).
fn column(r: &str) -> usize {
    r.chars().take_while(|c| c.is_ascii_alphabetic()).fold(0, |n, c| n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1)).saturating_sub(1)
}

/// An Excel day number (days since 1899-12-30) as yyyy-mm-dd, with the time if it has one.
pub fn excel_date(serial: f64) -> String {
    let days = serial.floor() as i64 - 25_569;   // 1970-01-01 is day 25569
    let secs = ((serial - serial.floor()) * 86_400.0).round() as u64;
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((days.max(0) as u64) * 86_400);
    let d = crate::personal::date(t);
    if secs == 0 { d } else { format!("{d} {:02}:{:02}", secs / 3600, secs / 60 % 60) }
}

/// Which cell styles are dates: the built-in date formats and any custom format with d, m or y
/// outside quotes (and not only a number format like "0.00").
fn date_styles(styles: &str) -> Vec<bool> {
    let custom: HashMap<String, String> = re(r#"<numFmt\b([^>]*)/?>"#).captures_iter(styles)
        .map(|c| attrs(&c[1])).filter_map(|a| Some((a.get("numFmtId")?.clone(), a.get("formatCode")?.clone()))).collect();
    let is_date_code = |code: &str| {
        let bare = re(r#""[^"]*"|\[[^\]]*\]|\\."#).replace_all(code, "").to_lowercase();
        bare.contains(['d', 'y']) || (bare.contains('m') && !bare.contains("0"))
    };
    let Some(xfs) = re(r"(?s)<cellXfs\b[^>]*>(.*?)</cellXfs>").captures(styles).map(|c| c[1].to_string()) else { return vec![] };
    re(r"<xf\b([^>]*)").captures_iter(&xfs).map(|c| {
        let id = attrs(&c[1]).get("numFmtId").cloned().unwrap_or_default();
        match id.parse::<u32>() {
            Ok(14..=22) | Ok(45..=47) => true,
            _ => custom.get(&id).map(|c| is_date_code(c)).unwrap_or(false),
        }
    }).collect()
}

pub fn xlsx(p: &Path) -> Result<String, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "Could not open this spreadsheet.".to_string())?;
    let shared: Vec<String> = part(&mut z, "xl/sharedStrings.xml").map(|x| SI.captures_iter(&x)
        .map(|c| T.captures_iter(&c[1]).map(|t| unxml(&t[1])).collect::<String>()).collect()).unwrap_or_default();
    let dates = part(&mut z, "xl/styles.xml").map(|s| date_styles(&s)).unwrap_or_default();
    // Sheet names in workbook order, and where each one's XML is.
    let wb = part(&mut z, "xl/workbook.xml").ok_or("Could not find the sheets in this spreadsheet.")?;
    let rels = part(&mut z, "xl/_rels/workbook.xml.rels").unwrap_or_default();
    let targets: HashMap<String, String> = re(r"<Relationship\b([^>]*)").captures_iter(&rels).map(|c| attrs(&c[1]))
        .filter_map(|a| Some((a.get("Id")?.clone(), a.get("Target")?.clone()))).collect();
    let sheets: Vec<(String, String)> = re(r"<sheet\b([^>]*)").captures_iter(&wb).enumerate().map(|(i, c)| {
        let a = attrs(&c[1]);
        let target = a.get("r:id").and_then(|id| targets.get(id)).cloned().unwrap_or(format!("worksheets/sheet{}.xml", i + 1));
        let path = if let Some(t) = target.strip_prefix('/') { t.to_string() } else { format!("xl/{target}") };
        (a.get("name").cloned().unwrap_or(format!("Sheet {}", i + 1)), path)
    }).collect();
    let mut out = String::new();
    let mut cells = 0;
    for (name, path) in sheets {
        let Some(xml) = part(&mut z, &path) else { continue };
        let mut rows: Vec<String> = Vec::new();
        for r in ROW.captures_iter(&xml) {
            let Some(body) = r.get(1) else { continue };
            let mut row: Vec<String> = Vec::new();
            for c in CELL.captures_iter(body.as_str()) {
                let a = attrs(&c[1]);
                let inner = c.get(2).map(|m| m.as_str()).unwrap_or("");
                let v = V.captures(inner).map(|m| unxml(&m[1])).unwrap_or_default();
                let text = match a.get("t").map(String::as_str) {
                    Some("s") => v.parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default(),
                    Some("inlineStr") => T.captures_iter(inner).map(|t| unxml(&t[1])).collect(),
                    Some("b") => if v == "1" { "TRUE".into() } else { "FALSE".into() },
                    Some("str") | Some("e") => v,
                    _ => {
                        let style = a.get("s").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                        match v.parse::<f64>() {
                            Ok(n) if dates.get(style).copied().unwrap_or(false) => excel_date(n),
                            Ok(n) if n.fract() != 0.0 && v.len() > 12 => format!("{}", (n * 1e6).round() / 1e6),
                            _ => v,
                        }
                    }
                };
                let col = a.get("r").map(|r| column(r)).unwrap_or(row.len());
                if col > 500 { continue; }
                while row.len() < col { row.push(String::new()); }
                row.push(csv_field(&text));
                cells += 1;
            }
            while row.last().map(|c| c.is_empty()).unwrap_or(false) { row.pop(); }
            rows.push(row.join(","));
            if cells > MAX_CELLS { break; }
        }
        while rows.last().map(|r| r.is_empty()).unwrap_or(false) { rows.pop(); }
        if rows.is_empty() { continue; }
        out.push_str(&format!("Sheet: {name}\n{}\n\n", rows.join("\n")));
        if cells > MAX_CELLS { out.push_str("(The rest of this spreadsheet was left out: it is very large.)\n"); break; }
    }
    if out.trim().is_empty() { return Err("This spreadsheet is empty.".into()); }
    Ok(out.trim_end().to_string())
}

/// OpenDocument spreadsheets: tables of rows of cells in content.xml.
pub fn ods(p: &Path) -> Result<String, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "Could not open this spreadsheet.".to_string())?;
    let xml = part(&mut z, "content.xml").ok_or("Could not find the sheets in this spreadsheet.")?;
    let table = re(r#"(?s)<table:table\b([^>]*)>(.*?)</table:table>"#);
    let row = re(r#"(?s)<table:table-row\b([^>]*?)(?:/>|>(.*?)</table:table-row>)"#);
    let cell = re(r#"(?s)<table:(?:covered-)?table-cell\b([^>]*?)(?:/>|>(.*?)</table:(?:covered-)?table-cell>)"#);
    let para = re(r"(?s)<text:p\b[^>]*>(.*?)</text:p>");
    let tag = re(r"<[^>]+>");
    let mut out = String::new();
    let mut cells = 0;
    for t in table.captures_iter(&xml) {
        let name = attrs(&t[1]).get("table:name").cloned().unwrap_or_default();
        let mut rows: Vec<String> = Vec::new();
        for r in row.captures_iter(&t[2]) {
            let repeat_row = attrs(&r[1]).get("table:number-rows-repeated").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
            let mut line: Vec<String> = Vec::new();
            for c in cell.captures_iter(r.get(2).map(|m| m.as_str()).unwrap_or("")) {
                let a = attrs(&c[1]);
                let text = if let Some(d) = a.get("office:date-value") { d.replace('T', " ").trim_end_matches(" 00:00:00").to_string() }
                    else {
                        para.captures_iter(c.get(2).map(|m| m.as_str()).unwrap_or("")).map(|p| unxml(&tag.replace_all(&p[1], ""))).collect::<Vec<_>>().join("\n")
                    };
                let n = a.get("table:number-columns-repeated").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
                for _ in 0..n.min(if text.is_empty() { 500 } else { 50 }) { line.push(csv_field(&text)); }
                cells += 1;
            }
            while line.last().map(|c| c.is_empty()).unwrap_or(false) { line.pop(); }
            let joined = line.join(",");
            for _ in 0..repeat_row.min(if joined.is_empty() { 1 } else { 100 }) { rows.push(joined.clone()); }
            if cells > MAX_CELLS { break; }
        }
        while rows.last().map(|r| r.is_empty()).unwrap_or(false) { rows.pop(); }
        if rows.is_empty() { continue; }
        out.push_str(&format!("Sheet: {name}\n{}\n\n", rows.join("\n")));
        if cells > MAX_CELLS { out.push_str("(The rest of this spreadsheet was left out: it is very large.)\n"); break; }
    }
    if out.trim().is_empty() { return Err("This spreadsheet is empty.".into()); }
    Ok(out.trim_end().to_string())
}

/// Apple Numbers, on a Mac with Numbers installed: Numbers itself exports a copy as .xlsx into
/// a temporary folder, then swper reads that. The person's file is opened, never saved; Numbers
/// closes it again (and quits, if swper started it).
pub fn numbers(p: &Path) -> Result<String, String> {
    if !cfg!(target_os = "macos") || !Path::new("/Applications/Numbers.app").exists() {
        return Err("Numbers files can only be read on a Mac with Numbers installed. In Numbers, use File > Export To > Excel or CSV, then use that file.".into());
    }
    let dir = std::env::temp_dir().join(format!("swper-numbers-{}-{}", std::process::id(), crate::personal::date(std::time::SystemTime::now())));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join("export.xlsx");
    let js = r#"function run(a) {
      const N = Application('Numbers'); const was = N.running();
      const open = was ? N.documents().find(d => { try { return d.file().toString() === a[0]; } catch (e) { return false; } }) : null;
      const doc = open || N.open(Path(a[0]));
      try { N.export(doc, { to: Path(a[1]), as: 'Microsoft Excel' }); }
      finally { if (!open) { try { doc.close({ saving: 'no' }); } catch (e) {} } if (!was) { try { N.quit({ saving: 'no' }); } catch (e) {} } }
      return 'ok';
    }"#;
    let r = crate::proc::no_window(&mut std::process::Command::new("/usr/bin/osascript")).args(["-l", "JavaScript", "-e", js]).arg(p).arg(&out)
        .stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string());
    let text = match r {
        Ok(o) if o.status.success() && out.exists() => xlsx(&out),
        Ok(o) => {
            let e = String::from_utf8_lossy(&o.stderr);
            Err(if e.contains("-1743") || e.to_lowercase().contains("not allowed") {
                "swper isn't allowed to use Numbers to read this file. The person can allow it in System Settings → Privacy & Security → Automation → swper → Numbers.".into()
            } else { "Numbers couldn't open this file. In Numbers, use File > Export To > Excel or CSV, then use that file.".into() })
        }
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_dir_all(&dir);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(path: &Path, parts: &[(&str, &str)]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, body) in parts { z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(body.as_bytes()).unwrap(); }
        z.finish().unwrap();
    }

    #[test]
    fn reads_a_card_statement_in_excel_with_its_dates() {
        let dir = std::env::temp_dir().join(format!("swper-sheets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("statement.xlsx");
        zip_of(&f, &[
            ("xl/workbook.xml", r#"<workbook><sheets><sheet name="March" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", r#"<sst><si><t>Date</t></si><si><t>Description</t></si><si><t>Amount</t></si><si><r><t>TRAILHEAD </t></r><r><t>OUTFITTERS, REFUND</t></r></si></sst>"#),
            ("xl/styles.xml", r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="mm/dd/yyyy"/></numFmts><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="4"/></cellXfs></styleSheet>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData>
                <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>
                <row r="2"><c r="A2" s="1"><v>46451</v></c><c r="B2" t="s"><v>3</v></c><c r="C2" s="2"><v>-129.95</v></c></row>
                <row r="3"><c r="A3" s="1"><v>46452</v></c><c r="C3"><v>12</v></c><c r="B3" t="inlineStr"><is><t>Coffee &amp; co</t></is></c></row>
            </sheetData></worksheet>"#),
        ]);
        let t = xlsx(&f).unwrap();
        assert!(t.starts_with("Sheet: March\nDate,Description,Amount\n"), "{t}");
        assert!(t.contains("2027-03-05,\"TRAILHEAD OUTFITTERS, REFUND\",-129.95"), "{t}");
        assert!(t.contains("Coffee & co"), "{t}");
        assert_eq!(excel_date(46451.5), "2027-03-05 12:00");

        let o = dir.join("budget.ods");
        zip_of(&o, &[("content.xml", r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Budget"><table:table-row><table:table-cell office:value-type="string"><text:p>Rent</text:p></table:table-cell>
            <table:table-cell office:value-type="float" office:value="1450"><text:p>1,450</text:p></table:table-cell></table:table-row>
            <table:table-row><table:table-cell office:value-type="date" office:date-value="2026-04-01"><text:p>04/01/26</text:p></table:table-cell>
            <table:table-cell table:number-columns-repeated="1000"/></table:table-row>
            <table:table-row table:number-rows-repeated="1048000"><table:table-cell table:number-columns-repeated="1024"/></table:table-row>
            </table:table></office:spreadsheet></office:body></office:document-content>"#)]);
        assert_eq!(ods(&o).unwrap(), "Sheet: Budget\nRent,\"1,450\"\n2026-04-01");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
