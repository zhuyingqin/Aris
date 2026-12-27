//! Bounded, read-only XLSX windows. Never evaluate formulas or follow external links.
use super::{
    invalid_input,
    office::{relations, xml, Package},
};
use crate::docx::{office_archive, read_bytes, xml_part};
use serde_json::{json, Value};
use std::io;

const BOOK: &str = "xl/workbook.xml";
type Point = (usize, usize); // row, column (1-based)
const LAST: Point = (1_048_576, 16_384);

fn point(value: &str) -> io::Result<Point> {
    let bad = || invalid_input("expected an XLSX address from A1 through XFD1048576");
    let value = value.strip_prefix('$').unwrap_or(value);
    let n = value.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&n) {
        return Err(bad());
    }
    let col = value[..n].bytes().fold(0, |c, b| {
        c * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1)
    });
    let digits = value[n..].strip_prefix('$').unwrap_or(&value[n..]);
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let row = digits.parse().map_err(|_| bad())?;
    if row == 0 || row > LAST.0 || col > LAST.1 {
        return Err(bad());
    }
    Ok((row, col))
}

fn bounds(value: &str) -> io::Result<(Point, Point)> {
    let (a, b) = value.split_once(':').unwrap_or((value, value));
    let (a, b) = (point(a)?, point(b)?);
    if a.0 > b.0 || a.1 > b.1 {
        return Err(invalid_input("reversed XLSX range"));
    }
    Ok((a, b))
}

fn address((row, mut col): Point) -> String {
    let mut s = row.to_string();
    while col > 0 {
        col -= 1;
        s.insert(0, char::from(b'A' + (col % 26) as u8));
        col /= 26;
    }
    s
}

fn rich_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.has_tag_name("t") && !n.ancestors().any(|a| a.has_tag_name("rPh")))
        .filter_map(|n| n.text())
        .collect()
}

pub(super) struct Sheet {
    pub name: String,
    pub part: String,
    state: String,
}

pub(super) fn sheets(zip: &mut Package<'_>) -> io::Result<Vec<Sheet>> {
    let links = relations(zip, BOOK, "/worksheet")?;
    let text = xml_part(zip, BOOK)?;
    let mut sheets = Vec::new();
    for n in xml(&text)?
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
    {
        let Some(part) = n
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_some())
            .and_then(|a| links.get(a.value()))
        else {
            continue;
        };
        if !part.starts_with("xl/worksheets/") || zip.index_for_name(part).is_none() {
            return Err(invalid_input("missing worksheet part"));
        }
        let name = n
            .attribute("name")
            .ok_or_else(|| invalid_input("missing worksheet name"))?;
        if sheets.len() >= 1024 || name.len() > 256 {
            return Err(invalid_input("excessive workbook metadata"));
        }
        sheets.push(Sheet {
            name: name.into(),
            part: part.clone(),
            state: n.attribute("state").unwrap_or("visible").into(),
        });
    }
    if sheets.is_empty() {
        return Err(invalid_input("no readable worksheets"));
    }
    Ok(sheets)
}

pub fn read_workbook(
    path: &str,
    sheet: Option<&str>,
    range: Option<&str>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> io::Result<Value> {
    let path = crate::file_ops::normalize_read_path(path)?;
    let bytes = read_bytes(&path)?;
    let mut zip = office_archive(&bytes, BOOK)?;
    let list = sheets(&mut zip)?;
    let selected = list
        .iter()
        .find(|s| sheet.map_or(s.state == "visible", |name| name == s.name))
        .ok_or_else(|| {
            invalid_input("worksheet not found; omit sheet to list visible worksheets")
        })?;
    let (mut start, end) = range.map(bounds).transpose()?.unwrap_or(((1, 1), LAST));
    let offset = offset.unwrap_or(0);
    start.0 = start.0.saturating_add(offset);
    if start.0 > end.0 {
        return Err(invalid_input("row offset outside requested range"));
    }
    let stop = end.0.min(start.0 + limit.unwrap_or(30).clamp(1, 100) - 1);
    let right = end.1.min(start.1 + 31);
    let shared = if zip.index_for_name("xl/sharedStrings.xml").is_some() {
        let text = xml_part(&mut zip, "xl/sharedStrings.xml")?;
        let doc = xml(&text)?;
        doc.descendants()
            .filter(|n| n.has_tag_name("si"))
            .map(rich_text)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let text = xml_part(&mut zip, &selected.part)?;
    let doc = xml(&text)?;
    let mut rows = Vec::new();
    let mut merges = Vec::new();
    let mut merges_truncated = false;
    let mut last = (0, 0);
    let mut next = None;
    let mut budget = 64 * 1024;
    let mut clipped = 0;
    let mut previous = 0;
    let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
    for row in doc.descendants().filter(|n| n.has_tag_name("row")) {
        let r = row
            .attribute("r")
            .map(str::parse::<usize>)
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or(previous + 1);
        if r <= previous || r > LAST.0 {
            return Err(invalid_input("invalid worksheet row order"));
        }
        previous = r;
        let mut col = 0;
        let mut cells = Vec::new();
        let mut row_kinds = Vec::new();
        let mut cuts = 0;
        for c in row.children().filter(|c| c.has_tag_name("c")) {
            let pos = c
                .attribute("r")
                .map(point)
                .transpose()?
                .unwrap_or((r, col + 1));
            if pos.0 != r || pos.1 <= col || pos.1 > LAST.1 {
                return Err(invalid_input("invalid cell order"));
            }
            col = pos.1;
            last = (r, last.1.max(col));
            if r < start.0 || r > end.0 || col < start.1 || col > right || next.is_some() {
                continue;
            }
            if r > stop {
                next = Some(stop + 1);
                continue;
            }
            let child = |tag: &str| c.children().find(|n| n.has_tag_name(tag));
            let raw = child("v").and_then(|n| n.text());
            let ty = c.attribute("t").unwrap_or("n");
            let inline;
            let value = match (ty, raw) {
                ("s", Some(i)) => Some(
                    shared
                        .get(i.parse::<usize>().map_err(io::Error::other)?)
                        .ok_or_else(|| invalid_input("invalid shared string index"))?
                        .as_str(),
                ),
                ("inlineStr", _) => {
                    inline = rich_text(c);
                    Some(inline.as_str())
                }
                _ => raw,
            };
            let formula = child("f");
            if value.is_none() && formula.is_none() {
                continue;
            }
            let mut clip = |s: &str| {
                if s.len() > 256 {
                    cuts += 1;
                }
                s[..s.floor_char_boundary(256)].to_owned()
            };
            let mut cell = json!({"ref":address(pos),"type":ty,"value":value.map(&mut clip)});
            if let Some(f) = formula {
                cell["formula"] = json!(clip(f.text().unwrap_or("")));
                if let Some(id) = f.attribute("si") {
                    cell["sharedFormulaId"] = json!(clip(id));
                }
            }
            row_kinds.push(match ty {
                "e" => "error",
                "b" => "boolean",
                "n" => "number",
                "d" => "date",
                _ => "text",
            });
            cells.push(cell);
        }
        if cells.is_empty() {
            continue;
        }
        let row = json!({"row":r,"cells":cells});
        let size = row.to_string().len();
        if size > budget && !rows.is_empty() {
            next = Some(r);
            continue;
        }
        budget = budget.saturating_sub(size);
        clipped += cuts;
        for k in row_kinds {
            *kinds.entry(k).or_default() += 1;
        }
        rows.push(row);
    }
    let bottom = next.map_or(stop, |r| stop.min(r - 1));
    for m in doc
        .descendants()
        .filter(|n| n.has_tag_name("mergeCell"))
        .filter_map(|n| n.attribute("ref"))
    {
        let (a, b) = bounds(m)?;
        if a.0 <= bottom && b.0 >= start.0 && a.1 <= right && b.1 >= start.1 {
            if merges.len() == 128 {
                merges_truncated = true;
                break;
            }
            merges.push(m);
        }
    }
    let catalog = list
        .iter()
        .map(|s| json!({"name":s.name,"state":s.state}))
        .collect::<Vec<_>>();
    Ok(
        json!({"type":"xlsx","file":{"filePath":path},"revision":crate::file_ops::content_revision(&bytes),
        "sheets":catalog,"sheet":selected.name,"usedThrough":(last.0!=0).then(||address(last)),
        "window":format!("{}:{}",address(start),address((bottom,right))),"rows":rows,"mergedRanges":merges,
        "mergedRangesTruncated":merges_truncated,"clippedFields":clipped,"cellTypes":kinds,
        "nextOffset":next.map(|n|offset+n-start.0),"nextColumn":(last.1.min(end.1)>right).then(||address((start.0,right+1))),
        "values":"Raw stored values. Formula caches may be missing or stale; no calculations or date style conversion."}),
    )
}
