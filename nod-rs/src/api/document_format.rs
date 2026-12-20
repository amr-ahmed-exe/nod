const KINDS: [(&str, &str, &[u8]); 4] = [
    (".pdf", "PDF", b"%PDF-"),
    (".docx", "Word", b"PK\x03\x04"),
    (".xlsx", "Excel", b"PK\x03\x04"),
    (".pptx", "PowerPoint", b"PK\x03\x04"),
];

pub fn check(names: &[&str], bytes: &[u8]) -> Result<(), String> {
    for name in names {
        let lower = name.to_ascii_lowercase();
        let Some((extension, label, start)) = KINDS
            .iter()
            .find(|(extension, _, _)| lower.ends_with(extension))
        else {
            continue;
        };
        if !bytes.starts_with(start) {
            let shown = name.rsplit('/').next().unwrap_or(name);
            return Err(format!(
                "{shown} is not a real {label} file: it does not start like one, so it is a text file that was copied or renamed. Write the text with workspace_write to a path ending {extension} and Nod makes the finished file. If that is refused, offer a .docx instead."
            ));
        }
    }
    Ok(())
}
