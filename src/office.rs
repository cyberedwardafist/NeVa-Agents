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

fn split_marks(s: &str, mark: &str) -> Vec<(String, bool)> {
    let p: Vec<&str> = s.split(mark).collect();
    let paired = p.len() % 2 == 1 && p.iter().skip(1).step_by(2).all(|x| !x.is_empty() && x.trim() == *x);
    if !paired {
        return vec![(s.to_string(), false)];
    }
    p.iter().enumerate().map(|(i, x)| (x.to_string(), i % 2 == 1)).collect()
}

/// Satu paragraf; mendukung **tebal** dan *miring*.
fn para(text: &str, size: u32, bold: bool) -> String {
    let mut runs = String::new();
    for (seg, strong) in split_marks(text, "**") {
        for (t, italic) in split_marks(&seg, "*") {
            let b = if bold || strong { "<w:b/>" } else { "" };
            let i = if italic { "<w:i/>" } else { "" };
            runs += &format!(r#"<w:r><w:rPr>{b}{i}<w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, esc(&t));
        }
    }
    format!("<w:p>{runs}</w:p>")
}

fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return String::new();
    }
    let grid = format!(r#"<w:gridCol w:w="{}"/>"#, 9000 / cols).repeat(cols);
    let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"].iter().map(|n| format!(r#"<w:{n} w:val="single" w:sz="4" w:color="808080"/>"#)).collect();
    let mut body = String::new();
    for (r, row) in rows.iter().enumerate() {
        body += "<w:tr>";
        for c in 0..cols {
            let shade = if r == 0 { r#"<w:tcPr><w:shd w:val="clear" w:fill="D9EAE5"/></w:tcPr>"# } else { "" };
            body += &format!("<w:tc>{shade}{}</w:tc>", para(row.get(c).map(String::as_str).unwrap_or(""), 20, r == 0));
        }
        body += "</w:tr>";
    }
    format!(r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>{borders}</w:tblBorders></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{body}</w:tbl><w:p/>"#)
}

/// Isi berupa teks: `# ` / `## ` judul, `- ` butir, `| a | b |` tabel, selain itu paragraf.
fn docx(a: &Value) -> Result<Vec<u8>, String> {
    let text = a["content"].as_str().filter(|s| !s.trim().is_empty()).ok_or("content kosong.")?;
    let mut body = String::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        if t.len() > 1 && t.starts_with('|') && t.ends_with('|') {
            if !t.chars().all(|c| "|-: ".contains(c)) {
                rows.push(t[1..t.len() - 1].split('|').map(|c| c.trim().to_string()).collect());
            }
            continue;
        }
        body += &table(&rows);
        rows.clear();
        body += &if let Some(h) = l.strip_prefix("# ") {
            para(h, 36, true)
        } else if let Some(h) = l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")) {
            para(h, 28, true)
        } else if let Some(item) = l.strip_prefix("- ") {
            para(&format!("• {item}"), 22, false)
        } else {
            para(l, 22, false)
        };
    }
    body += &table(&rows);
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
        let mut widths: Vec<usize> = Vec::new();
        for (r, row) in sh["rows"].as_array().into_iter().flatten().enumerate() {
            data += &format!(r#"<row r="{}">"#, r + 1);
            for (c, v) in row.as_array().into_iter().flatten().enumerate() {
                let at = format!("{}{}", col(c), r + 1);
                if widths.len() <= c {
                    widths.resize(c + 1, 8);
                }
                let len = v.as_str().filter(|s| !s.starts_with('=')).map_or(8, |s| s.chars().count() + 3);
                widths[c] = widths[c].max(len.min(60));
                let st = if r == 0 { r#" s="1""# } else { "" };
                data += &match v {
                    Value::Number(x) => format!(r#"<c r="{at}"{st}><v>{x}</v></c>"#),
                    Value::String(s) if s.starts_with('=') => format!(r#"<c r="{at}"{st}><f>{}</f></c>"#, esc(&s[1..])),
                    Value::String(s) => format!(r#"<c r="{at}"{st} t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, esc(s)),
                    Value::Bool(b) => format!(r#"<c r="{at}"{st} t="b"><v>{}</v></c>"#, u8::from(*b)),
                    _ => String::new(),
                };
            }
            data += "</row>";
        }
        let cols: String = widths.iter().enumerate().map(|(i, w)| format!(r#"<col min="{0}" max="{0}" width="{w}" customWidth="1"/>"#, i + 1)).collect();
        let cols = if cols.is_empty() { cols } else { format!("<cols>{cols}</cols>") };
        let name: String = sh["name"].as_str().unwrap_or("").chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
        let name = if name.is_empty() { format!("Sheet{n}") } else { name };
        list += &format!(r#"<sheet name="{}" sheetId="{n}" r:id="rId{n}"/>"#, esc(&name));
        let path = format!("xl/worksheets/sheet{n}.xml");
        parts.push((path.clone(), format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{cols}<sheetData>{data}</sheetData></worksheet>"#)));
        types.push((path, "spreadsheetml.worksheet".into()));
        links.push(("worksheet", format!("worksheets/sheet{n}.xml")));
    }
    parts.push(("xl/styles.xml".into(), r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF2E6B6A"/></patternFill></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf xfId="0"/><xf xfId="0" fontId="1" fillId="2" applyFont="1" applyFill="1"/></cellXfs></styleSheet>"#.to_string()));
    types.push(("xl/styles.xml".into(), "spreadsheetml.styles".into()));
    links.push(("styles", "styles.xml".to_string()));
    parts.push(("xl/workbook.xml".into(), format!(r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{NS_R}"><sheets>{list}</sheets></workbook>"#)));
    parts.push(("xl/_rels/workbook.xml.rels".into(), rels(&links)));
    types.push(("xl/workbook.xml".into(), "spreadsheetml.sheet.main".into()));
    pack(parts, &types, "xl/workbook.xml")
}

fn textbox(id: u32, y: u32, height: u32, size: u32, color: &str, lines: &[String]) -> String {
    let ps: String = lines.iter().map(|l| format!(r#"<a:p><a:r><a:rPr lang="id-ID" sz="{size}"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#, esc(l))).collect();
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
    let accent = a["color"].as_str().map(|c| c.trim_start_matches('#')).filter(|c| c.len() == 6 && c.chars().all(|x| x.is_ascii_hexdigit())).unwrap_or("2E6B6A");
    let bar = format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name="Pita"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="12192000" cy="1500000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill></p:spPr></p:sp>"#);
    let mut links = vec![("slideMaster", "slideMasters/slideMaster1.xml".to_string())];
    for (i, s) in slides.iter().enumerate() {
        let n = i + 1;
        let title = vec![s["title"].as_str().unwrap_or("").to_string()];
        let bullets: Vec<String> = s["bullets"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|b| format!("• {b}")).collect();
        let shapes = bar.clone() + &textbox(2, 300_000, 900_000, 3600, "FFFFFF", &title) + &textbox(3, 1_800_000, 4_600_000, 2000, "222222", &bullets);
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
        "pdf" => pdf(a),
        _ => Err("path harus berakhiran .docx, .xlsx, .pptx, atau .pdf".into()),
    }
}

fn pdf_bytes(s: &str) -> Vec<u8> {
    let mut o = Vec::new();
    for c in s.chars() {
        let b = match c {
            '•' => b'-',
            c if (c as u32) < 256 => c as u8,
            _ => b'?',
        };
        if matches!(b, b'(' | b')' | b'\\') {
            o.push(b'\\');
        }
        o.push(b);
    }
    o
}

fn pdf_obj(out: &mut Vec<u8>, offs: &mut Vec<usize>, body: &[u8]) {
    offs.push(out.len());
    out.extend(format!("{} 0 obj\n", offs.len()).bytes());
    out.extend(body);
    out.extend(b"\nendobj\n");
}

/// PDF A4 sederhana: teks Latin saja (Helvetica), judul tebal, bungkus baris otomatis.
fn pdf(a: &Value) -> Result<Vec<u8>, String> {
    let text = a["content"].as_str().filter(|s| !s.trim().is_empty()).ok_or("content kosong.")?;
    let mut pages: Vec<Vec<u8>> = vec![Vec::new()];
    let mut y = 800.0f32;
    for l in text.lines() {
        let (t, size, bold) = if let Some(h) = l.strip_prefix("# ") {
            (h.to_string(), 20.0f32, true)
        } else if let Some(h) = l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")) {
            (h.to_string(), 15.0, true)
        } else if let Some(i) = l.strip_prefix("- ") {
            (format!("- {i}"), 11.0, false)
        } else {
            (l.replace("**", ""), 11.0, false)
        };
        let max = (480.0 / (size * 0.5)) as usize;
        let (mut rows, mut cur) = (Vec::new(), String::new());
        for w in t.split_whitespace() {
            if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > max {
                rows.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur += w;
        }
        rows.push(cur);
        for r in rows {
            y -= size * 1.4;
            if y < 50.0 {
                pages.push(Vec::new());
                y = 800.0 - size * 1.4;
            }
            if !r.is_empty() {
                let p = pages.last_mut().unwrap();
                p.extend(format!("BT /F{} {} Tf 50 {:.1} Td (", if bold { 2 } else { 1 }, size, y).bytes());
                p.extend(pdf_bytes(&r));
                p.extend(b") Tj ET\n");
            }
        }
    }
    let n = pages.len();
    let (mut out, mut offs) = (b"%PDF-1.4\n".to_vec(), Vec::new());
    pdf_obj(&mut out, &mut offs, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 6 + 2 * i)).collect();
    pdf_obj(&mut out, &mut offs, format!("<< /Type /Pages /Count {n} /Kids [{}] >>", kids.join(" ")).as_bytes());
    pdf_obj(&mut out, &mut offs, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    pdf_obj(&mut out, &mut offs, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>");
    for (i, p) in pages.iter().enumerate() {
        let mut c = format!("<< /Length {} >>\nstream\n", p.len()).into_bytes();
        c.extend(p);
        c.extend(b"endstream");
        pdf_obj(&mut out, &mut offs, &c);
        let pg = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>", 5 + 2 * i);
        pdf_obj(&mut out, &mut offs, pg.as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).bytes());
    for o in &offs {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", offs.len() + 1).bytes());
    Ok(out)
}

fn inline_html(s: &str) -> String {
    let (mut out, mut bold) = (String::new(), false);
    for (i, part) in esc(s).split("**").enumerate() {
        if i > 0 {
            out += if bold { "</b>" } else { "<b>" };
            bold = !bold;
        }
        out += part;
    }
    if bold {
        out += "</b>";
    }
    out
}

/// Markdown ringan → HTML siap cetak (judul, butir, tabel, tebal).
pub fn md_html(text: &str) -> String {
    let (mut b, mut rows, mut list): (String, Vec<Vec<String>>, bool) = (String::new(), Vec::new(), false);
    let flush = |b: &mut String, rows: &mut Vec<Vec<String>>, list: &mut bool, keep_list: bool| {
        if !rows.is_empty() {
            *b += "<table>";
            for (i, r) in rows.iter().enumerate() {
                let t = if i == 0 { "th" } else { "td" };
                *b += &format!("<tr>{}</tr>", r.iter().map(|c| format!("<{t}>{}</{t}>", inline_html(c))).collect::<String>());
            }
            *b += "</table>";
            rows.clear();
        }
        if *list && !keep_list {
            *b += "</ul>";
            *list = false;
        }
    };
    for l in text.lines() {
        let t = l.trim();
        if t.len() > 1 && t.starts_with('|') && t.ends_with('|') {
            if !t.chars().all(|c| "|-: ".contains(c)) {
                rows.push(t[1..t.len() - 1].split('|').map(|c| c.trim().to_string()).collect());
            }
            continue;
        }
        let is_li = t.starts_with("- ") || t.starts_with("* ");
        flush(&mut b, &mut rows, &mut list, is_li);
        if is_li {
            if !list {
                b += "<ul>";
                list = true;
            }
            b += &format!("<li>{}</li>", inline_html(&t[2..]));
        } else if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("## ")) {
            b += &format!("<h2>{}</h2>", inline_html(h));
        } else if let Some(h) = t.strip_prefix("# ") {
            b += &format!("<h1>{}</h1>", inline_html(h));
        } else if !t.is_empty() {
            b += &format!("<p>{}</p>", inline_html(t));
        }
    }
    flush(&mut b, &mut rows, &mut list, false);
    format!("<!doctype html><meta charset=\"utf-8\"><style>@page{{size:A4;margin:18mm}}body{{font:11pt/1.5 'Segoe UI',Arial,'Noto Sans',sans-serif;color:#111}}h1{{font-size:22pt}}h2{{font-size:15pt;margin-top:1.2em}}table{{border-collapse:collapse;width:100%;margin:8px 0}}th,td{{border:1px solid #888;padding:4px 8px;text-align:left}}th{{background:#eee}}</style>{b}")
}

fn find_browser() -> Option<std::path::PathBuf> {
    let mut c: Vec<String> = vec![
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe".into(),
        r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe".into(),
    ];
    for n in ["google-chrome", "chromium", "chromium-browser", "microsoft-edge"] {
        for d in ["/usr/bin", "/usr/local/bin", "/snap/bin"] {
            c.push(format!("{d}/{n}"));
        }
    }
    c.into_iter().map(std::path::PathBuf::from).find(|p| p.exists())
}

/// PDF penuh lewat Edge/Chrome tanpa tampilan: tabel, CSS, dan huruf apa pun (Unicode) tercetak benar.
pub async fn pdf_via_browser(out: &std::path::Path, md: &str) -> Result<(), String> {
    let exe = find_browser().ok_or("tidak ada Edge/Chrome")?;
    if md.trim().is_empty() {
        return Err("content kosong.".into());
    }
    let tmp = std::env::temp_dir().join(format!("neva-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let html = tmp.join("in.html");
    std::fs::write(&html, md_html(md)).map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--headless=new").arg("--disable-gpu").arg("--no-pdf-header-footer").arg(format!("--user-data-dir={}", tmp.join("profile").display())).arg(format!("--print-to-pdf={}", out.display())).arg(format!("file:///{}", html.to_string_lossy().replace('\\', "/").trim_start_matches('/'))).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let run = tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output()).await;
    let _ = std::fs::remove_dir_all(&tmp);
    match run {
        Ok(Ok(_)) if out.exists() => Ok(()),
        _ => Err("browser gagal membuat PDF".into()),
    }
}
