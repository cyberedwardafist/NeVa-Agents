//! Membuat berkas .docx / .xlsx / .pptx (OOXML) tanpa Microsoft Office.
use serde_json::Value;
use std::io::{Cursor, Write};

const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_P: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const CT: &str = "application/vnd.openxmlformats-officedocument";

type Parts = Vec<(String, String)>;

fn esc(s: &str) -> String {
    s.chars()
        .filter(|&c| c >= ' ' || c == '\t' || c == '\n')
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn rels(items: &[(&str, String)]) -> String {
    let body: String = items
        .iter()
        .enumerate()
        .map(|(i, (kind, target))| format!(r#"<Relationship Id="rId{}" Type="{NS_R}/{kind}" Target="{target}"/>"#, i + 1))
        .collect();
    format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{body}</Relationships>"#)
}

fn pack(mut parts: Parts, types: &[(String, String)], main: &str) -> Result<Vec<u8>, String> {
    let over: String = types.iter().map(|(p, t)| format!(r#"<Override PartName="/{p}" ContentType="{CT}.{t}+xml"/>"#)).collect();
    parts.push(("[Content_Types].xml".into(), format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{over}</Types>"#)));
    parts.push(("_rels/.rels".into(), rels(&[("officeDocument", main.to_string())])));
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, xml) in parts {
        z.start_file(name, zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        z.write_all(xml.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Isi berupa teks: `# ` / `## ` judul, `- ` butir, selain itu paragraf.
fn docx(a: &Value) -> Result<Vec<u8>, String> {
    let text = a["content"].as_str().filter(|s| !s.trim().is_empty()).ok_or("content kosong.")?;
    let body: String = text
        .lines()
        .map(|l| {
            let (t, size, bold) = if let Some(t) = l.strip_prefix("# ") {
                (t.to_string(), 36, true)
            } else if let Some(t) = l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")) {
                (t.to_string(), 28, true)
            } else if let Some(t) = l.strip_prefix("- ") {
                (format!("• {t}"), 22, false)
            } else {
                (l.to_string(), 22, false)
            };
            let b = if bold { "<w:b/>" } else { "" };
            format!(r#"<w:p><w:r><w:rPr>{b}<w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, esc(&t))
        })
        .collect();
    let doc = format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#);
    let types = [("word/document.xml".to_string(), "wordprocessingml.document.main".to_string())];
    pack(vec![("word/document.xml".into(), doc)], &types, "word/document.xml")
}

fn col(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            return s;
        }
        i = i / 26 - 1;
    }
}

/// sheets: [{name, rows: [[nilai]]}]; teks berawalan "=" menjadi rumus.
fn xlsx(a: &Value) -> Result<Vec<u8>, String> {
    let sheets = a["sheets"].as_array().filter(|s| !s.is_empty()).ok_or("sheets kosong.")?;
    let (mut parts, mut types, mut list, mut links) = (Parts::new(), Parts::new(), String::new(), Vec::new());
    for (i, sh) in sheets.iter().enumerate() {
        let n = i + 1;
        let mut data = String::new();
        for (r, row) in sh["rows"].as_array().into_iter().flatten().enumerate() {
            data += &format!(r#"<row r="{}">"#, r + 1);
            for (c, v) in row.as_array().into_iter().flatten().enumerate() {
                let at = format!("{}{}", col(c), r + 1);
                data += &match v {
                    Value::Number(x) => format!(r#"<c r="{at}"><v>{x}</v></c>"#),
                    Value::String(s) if s.starts_with('=') => format!(r#"<c r="{at}"><f>{}</f></c>"#, esc(&s[1..])),
                    Value::String(s) => format!(r#"<c r="{at}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, esc(s)),
                    Value::Bool(b) => format!(r#"<c r="{at}" t="b"><v>{}</v></c>"#, u8::from(*b)),
                    _ => String::new(),
                };
            }
            data += "</row>";
        }
        let name: String = sh["name"].as_str().unwrap_or("").chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
        let name = if name.is_empty() { format!("Sheet{n}") } else { name };
        list += &format!(r#"<sheet name="{}" sheetId="{n}" r:id="rId{n}"/>"#, esc(&name));
        let path = format!("xl/worksheets/sheet{n}.xml");
        parts.push((path.clone(), format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#)));
        types.push((path, "spreadsheetml.worksheet".into()));
        links.push(("worksheet", format!("worksheets/sheet{n}.xml")));
    }
    parts.push(("xl/workbook.xml".into(), format!(r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{NS_R}"><sheets>{list}</sheets></workbook>"#)));
    parts.push(("xl/_rels/workbook.xml.rels".into(), rels(&links)));
    types.push(("xl/workbook.xml".into(), "spreadsheetml.sheet.main".into()));
    pack(parts, &types, "xl/workbook.xml")
}

fn textbox(id: u32, y: u32, height: u32, size: u32, lines: &[String]) -> String {
    let ps: String = lines.iter().map(|l| format!(r#"<a:p><a:r><a:rPr lang="id-ID" sz="{size}"/><a:t>{}</a:t></a:r></a:p>"#, esc(l))).collect();
    let ps = if ps.is_empty() { "<a:p/>".to_string() } else { ps };
    format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Teks {id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="600000" y="{y}"/><a:ext cx="10992000" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr wrap="square"><a:normAutofit/></a:bodyPr>{ps}</p:txBody></p:sp>"#)
}

fn tree(shapes: &str) -> String {
    format!(r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld>"#)
}

fn theme() -> String {
    let colors: String = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "1F3A3A"), ("lt2", "EEEEEE"), ("accent1", "2E6B6A"), ("accent2", "7FB5A4"), ("accent3", "C0504D"), ("accent4", "8064A2"), ("accent5", "4BACC6"), ("accent6", "F79646"), ("hlink", "0000FF"), ("folHlink", "800080")]
        .iter()
        .map(|(n, c)| format!(r#"<a:{n}><a:srgbClr val="{c}"/></a:{n}>"#))
        .collect();
    let font = r#"<a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#.repeat(3);
    let line = format!(r#"<a:ln w="9525">{}</a:ln>"#, r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#).repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="NeVa"><a:themeElements><a:clrScheme name="NeVa">{colors}</a:clrScheme><a:fontScheme name="NeVa"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="NeVa"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#)
}

/// slides: [{title, bullets: [teks]}]
fn pptx(a: &Value) -> Result<Vec<u8>, String> {
    let slides = a["slides"].as_array().filter(|s| !s.is_empty()).ok_or("slides kosong.")?;
    let (mut parts, mut types, mut ids) = (Parts::new(), Parts::new(), String::new());
    let mut links = vec![("slideMaster", "slideMasters/slideMaster1.xml".to_string())];
    for (i, s) in slides.iter().enumerate() {
        let n = i + 1;
        let title = vec![s["title"].as_str().unwrap_or("").to_string()];
        let bullets: Vec<String> = s["bullets"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|b| format!("• {b}")).collect();
        let shapes = textbox(2, 400_000, 1_100_000, 3600, &title) + &textbox(3, 1_700_000, 4_600_000, 2000, &bullets);
        let path = format!("ppt/slides/slide{n}.xml");
        parts.push((path.clone(), format!("<p:sld {NS_P}>{}</p:sld>", tree(&shapes))));
        parts.push((format!("ppt/slides/_rels/slide{n}.xml.rels"), rels(&[("slideLayout", "../slideLayouts/slideLayout1.xml".into())])));
        types.push((path, "presentationml.slide".into()));
        ids += &format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + n, n + 1);
        links.push(("slide", format!("slides/slide{n}.xml")));
    }
    parts.push(("ppt/presentation.xml".into(), format!(r#"<p:presentation {NS_P}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#)));
    parts.push(("ppt/_rels/presentation.xml.rels".into(), rels(&links)));
    parts.push(("ppt/slideMasters/slideMaster1.xml".into(), format!(r#"<p:sldMaster {NS_P}>{}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#, tree(""))));
    parts.push(("ppt/slideMasters/_rels/slideMaster1.xml.rels".into(), rels(&[("slideLayout", "../slideLayouts/slideLayout1.xml".into()), ("theme", "../theme/theme1.xml".into())])));
    parts.push(("ppt/slideLayouts/slideLayout1.xml".into(), format!("<p:sldLayout {NS_P}>{}</p:sldLayout>", tree(""))));
    parts.push(("ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(), rels(&[("slideMaster", "../slideMasters/slideMaster1.xml".into())])));
    parts.push(("ppt/theme/theme1.xml".into(), theme()));
    for (p, t) in [("ppt/presentation.xml", "presentationml.presentation.main"), ("ppt/slideMasters/slideMaster1.xml", "presentationml.slideMaster"), ("ppt/slideLayouts/slideLayout1.xml", "presentationml.slideLayout"), ("ppt/theme/theme1.xml", "theme")] {
        types.push((p.into(), t.into()));
    }
    pack(parts, &types, "ppt/presentation.xml")
}

/// Jenis berkas ditentukan oleh akhiran path.
pub fn build(path: &str, a: &Value) -> Result<Vec<u8>, String> {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "docx" => docx(a),
        "xlsx" => xlsx(a),
        "pptx" => pptx(a),
        _ => Err("path harus berakhiran .docx, .xlsx, atau .pptx".into()),
    }
}
