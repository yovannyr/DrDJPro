use super::*;
use ab_glyph::{Font, FontRef};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const FONT: &[u8] = include_bytes!("../../../ui/layout-fonts/LiberationSans-Regular.ttf");

fn label(de: &'static str, es: &'static str, en: &'static str) -> &'static str {
    use crate::language::Language;
    match crate::language::current() {
        Language::German => de,
        Language::Spanish => es,
        Language::English => en,
    }
}

pub(super) fn write(
    db: &Connection,
    id: &str,
    out: &mut impl Write,
    include_personal: bool,
) -> Result<(), String> {
    let (name, start, duration, loads, venue, listeners): (
        String,
        i64,
        i64,
        u32,
        Option<String>,
        Option<i32>,
    ) = db
        .query_row(
            "SELECT name,started_ms,elapsed_ms,loads,venue,listeners FROM mix_sessions WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let (moves, quality): (i64, Option<f64>) = db
        .query_row(
            "SELECT count(*),avg(quality) FROM mix_handoffs WHERE session_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let (played,bpm,energy):(i64,Option<f64>,Option<u8>)=db.query_row("SELECT count(DISTINCT CASE WHEN first_play_ms IS NOT NULL THEN path END),avg(bpm),max(energy)
        FROM mix_loads WHERE session_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e|e.to_string())?;
    let recordings: i64 = db
        .query_row(
            "SELECT count(*) FROM mix_recordings WHERE session_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let date = chrono::DateTime::from_timestamp_millis(start)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M %:z")
                .to_string()
        })
        .unwrap_or_default();
    let sec = duration / 1000;
    let mut lines = vec![
        (13., "Dr. DJ Pro".to_owned()),
        (
            23.,
            if include_personal {
                name
            } else {
                label("Mixbericht", "Informe de mezcla", "Mix report").to_owned()
            },
        ),
        (
            14.,
            format!(
                "{}   {}:{:02}:{:02}",
                label("Mixdauer", "Duración de la mezcla", "Mix duration"),
                sec / 3600,
                sec / 60 % 60,
                sec % 60
            ),
        ),
        (
            14.,
            format!(
                "{}   {loads}",
                label("Geladene Tracks", "Pistas cargadas", "Tracks loaded")
            ),
        ),
        (
            14.,
            format!(
                "{}   {played}",
                label(
                    "Unterschiedliche gespielte Tracks",
                    "Pistas distintas reproducidas",
                    "Distinct tracks played"
                )
            ),
        ),
        (
            14.,
            format!(
                "{}   {moves}",
                label("Übergänge", "Transiciones", "Transitions")
            ),
        ),
    ];
    if include_personal {
        lines.insert(2, (12., date));
    }
    if let Some(q) = quality {
        lines.push((
            14.,
            format!(
                "{}   {q:.0}/100",
                label(
                    "Mittlere Mixqualität",
                    "Calidad media",
                    "Average mix quality"
                )
            ),
        ));
    }
    if let Some(b) = bpm {
        lines.push((14., format!("Ø BPM   {b:.1}")));
    }
    if let Some(e) = energy {
        lines.push((
            14.,
            format!(
                "{}   {e}%",
                label("Spitzenenergie", "Energía máxima", "Peak energy")
            ),
        ));
    }
    if let Some(v) = venue.filter(|_| include_personal) {
        lines.push((
            14.,
            format!("{}   {v}", label("Veranstaltungsort", "Lugar", "Venue")),
        ));
    }
    if let Some(n) = listeners.filter(|_| include_personal) {
        lines.push((
            14.,
            format!("{}   {n}", label("Hörerzahl", "Oyentes", "Listeners")),
        ));
    }
    lines.push((
        14.,
        format!(
            "{}   {recordings}",
            label(
                "Aufnahmesegmente",
                "Segmentos grabados",
                "Recording segments"
            )
        ),
    ));
    let mut genres=db.prepare("SELECT genre,count(*) FROM mix_loads WHERE session_id=?1 AND genre<>'' GROUP BY genre COLLATE NOCASE
        ORDER BY count(*) DESC,min(seq) LIMIT 5").map_err(|e|e.to_string())?;
    let rows = genres
        .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut show_heading = true;
    for row in rows {
        let (genre, n) = row.map_err(|e| e.to_string())?;
        if !include_personal && contains_location(&genre) {
            continue;
        }
        if show_heading {
            show_heading = false;
            lines.push((
                16.,
                label(
                    "Häufigste Genres",
                    "Géneros más frecuentes",
                    "Most frequent genres",
                )
                .to_owned(),
            ));
        }
        lines.push((12., format!("{genre}   {n}")));
    }
    if !include_personal {
        return document(lines, None, out).map_err(|e| e.to_string());
    }
    let path: Option<String> = db
        .query_row(
            "SELECT path FROM mix_recordings WHERE session_id=?1 ORDER BY path LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let link = path
        .as_deref()
        .and_then(|p| url::Url::from_file_path(p).ok());
    document(lines, link.as_ref(), out).map_err(|e| e.to_string())
}

fn stream(data: &[u8], attrs: &str) -> Vec<u8> {
    let mut object = format!("<< /Length {} {attrs} >>\nstream\n", data.len()).into_bytes();
    object.extend_from_slice(data);
    object.extend_from_slice(b"\nendstream");
    object
}

fn document(
    mut lines: Vec<(f32, String)>,
    link: Option<&url::Url>,
    out: &mut impl Write,
) -> io::Result<()> {
    let font = FontRef::try_from_slice(FONT).map_err(io::Error::other)?;
    let units = font
        .units_per_em()
        .ok_or_else(|| io::Error::other("Missing font metrics"))?;
    let mut cids = BTreeMap::new();
    let mut widths = String::new();
    let mut map = vec![0, 0];
    let mut content = String::from("0.12 0.18 0.24 rg\n");
    let mut y = 785.;
    let mut link_y = 0.;
    if link.is_some() {
        lines.push((
            13.,
            label("Aufnahme öffnen", "Abrir grabación", "Open recording").into(),
        ));
    }
    let last = lines.len() - 1;
    for (index, (size, line)) in lines.into_iter().enumerate() {
        if index == last && link.is_some() {
            link_y = y;
            content.push_str("0.05 0.30 0.55 rg\n");
        }
        let mut line_width = 0.;
        let mut encoded = String::new();
        for ch in line.chars().filter(|c| !c.is_control()) {
            let gid = font.glyph_id(ch);
            let width = (1000. * font.h_advance_unscaled(gid) / units).round() as u16;
            line_width += f32::from(width) * size / 1000.;
            if line_width > 504. {
                break;
            }
            let next = 1 + cids.len() as u16;
            let cid = *cids.entry(ch).or_insert_with(|| {
                map.extend_from_slice(&gid.0.to_be_bytes());
                write!(widths, " {width}").unwrap();
                next
            });
            write!(encoded, "{cid:04X}").unwrap();
        }
        writeln!(content, "BT /F1 {size} Tf 46 {y} Td <{encoded}> Tj ET").unwrap();
        y -= size + 17.;
    }
    let mut unicode=String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def /CMapName /MixUnicode def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange\n");
    let entries = cids.into_iter().collect::<Vec<_>>();
    for chunk in entries.chunks(100) {
        writeln!(unicode, "{} beginbfchar", chunk.len()).unwrap();
        for &(ch, cid) in chunk {
            write!(unicode, "<{cid:04X}> <").unwrap();
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(unicode, "{unit:04X}").unwrap();
            }
            unicode.push_str(">\n");
        }
        unicode.push_str("endbfchar\n");
    }
    unicode.push_str("endcmap CMapName currentdict /CMap defineresource pop end end");
    let mut zipped = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zipped.write_all(FONT)?;
    let mut objects=vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R {} >>",if link.is_some(){"/Annots [11 0 R]"}else{""}).into_bytes(),
        stream(content.as_bytes(),""),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /LiberationSans /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 10 0 R >>".to_vec(),
        format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /LiberationSans /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 7 0 R /CIDToGIDMap 9 0 R /W [1 [{widths}]] >>").into_bytes(),
        b"<< /Type /FontDescriptor /FontName /LiberationSans /Flags 32 /FontBBox [-544 -303 1301 980] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 688 /StemV 80 /FontFile2 8 0 R >>".to_vec(),
        stream(&zipped.finish()?, &format!("/Filter /FlateDecode /Length1 {}",FONT.len())),
        stream(&map,""),stream(unicode.as_bytes(),"")];
    if let Some(uri) = link {
        let hex = uri
            .as_str()
            .as_bytes()
            .iter()
            .fold(String::new(), |mut s, b| {
                write!(s, "{b:02X}").unwrap();
                s
            });
        objects.push(format!("<< /Type /Annot /Subtype /Link /Rect [46 {} 200 {}] /Border [0 0 0] /A << /S /URI /URI <{hex}> >> >>",link_y-3.,link_y+14.).into_bytes());
    }
    let header = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n";
    out.write_all(header)?;
    let mut position = header.len();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(position);
        let prefix = format!("{} 0 obj\n", i + 1);
        out.write_all(prefix.as_bytes())?;
        out.write_all(object)?;
        out.write_all(b"\nendobj\n")?;
        position += prefix.len() + object.len() + 8;
    }
    writeln!(out, "xref\n0 {}\n0000000000 65535 f ", objects.len() + 1)?;
    for offset in offsets {
        writeln!(out, "{offset:010} 00000 n ")?;
    }
    writeln!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{position}\n%%EOF",
        objects.len() + 1
    )
}
