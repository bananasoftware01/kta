//! Rendering a declaration's original XML for the detail tab. The official
//! iTaxViewer XSLT bundle (from the sibling hddt project) turns the filing into
//! the tax form's own HTML; when Python/lxml or the bundle cannot run, the raw
//! XML is shown pretty-printed so the file is still readable.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::domain::{Document, document_folder};

const TRANSFORM_PY: &[u8] = include_bytes!("../../assets/itax/transform.py");
const DATA_TAR: &[u8] = include_bytes!("../../assets/itax/data.tar.gz");
const CSS: &str = include_str!("../../assets/itax/ihtkk.css");
const CSS_NTDT: &str = include_str!("../../assets/itax/ihtkk_ntdt.css");

/// Renders the declaration's `ToKhai.xml` as a self-contained HTML page.
pub fn render_document(document: &Document) -> Result<String, String> {
    let folder = document_folder(&document.company_id, document.submitted_on, &document.id);
    let path = crate::ui::reveal::root(&document.company_id).join(format!("{folder}/ToKhai.xml"));
    if !path.is_file() {
        return Err("Chưa có tệp XML gốc — bấm \"Tải tệp\" để tải về.".to_string());
    }
    render_file(&path)
}

/// Renders any XML file from a declaration's folder: the official form for the
/// main `ToKhai.xml`, a readable XML page for a notification/attachment.
pub fn render_file(path: &std::path::Path) -> Result<String, String> {
    render_file_on(path, "#f3f4f6")
}

/// Renders a declaration file with the app's current background behind the
/// paper sheet, so the viewer blends into the pane instead of painting a grey
/// rectangle of its own.
pub fn render_file_on(path: &std::path::Path, background: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let xml = String::from_utf8_lossy(&bytes);
    match render_official(&xml) {
        Ok(html) => Ok(wrap_page(&html, background)),
        Err(_) => Ok(fallback_page(&xml, background)),
    }
}

fn render_official(xml: &str) -> Result<String, String> {
    // The installer ships a PyInstaller helper beside the app binary: it carries
    // Python + lxml + the XSLT data, so a machine without any of them still
    // renders the official forms.
    if let Some(helper) = bundled_helper() {
        #[allow(unused_mut)]
        let mut command = Command::new(helper);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        return run_transform(command, xml);
    }

    // Development fallback: run the embedded script with the system Python.
    let dir = itax_dir().ok_or("Không tìm thấy thư mục dữ liệu")?;
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let script = dir.join("transform.py");
    let data = dir.join("data.tar.gz");
    write_if_changed(&script, TRANSFORM_PY).map_err(|error| error.to_string())?;
    write_if_changed(&data, DATA_TAR).map_err(|error| error.to_string())?;

    let python = std::env::var("PYTHON_BIN").unwrap_or_else(|_| "python3".to_string());
    let mut command = Command::new(python);
    command.arg(&script);
    run_transform(command, xml)
}

fn bundled_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = if cfg!(windows) {
        "itax-transform.exe"
    } else {
        "itax-transform"
    };
    let path = dir.join(name);
    path.is_file().then_some(path)
}

fn run_transform(mut command: Command, xml: &str) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(xml.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    if !json
        .get("success")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return Err(json
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Không dựng được tờ khai")
            .to_string());
    }
    json.get("html")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Bộ chuyển đổi không trả về HTML".to_string())
}

fn itax_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kta").join("itax"))
}

fn write_if_changed(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
        return Ok(());
    }
    std::fs::write(path, bytes)
}

fn wrap_page(body: &str, background: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="vi">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Tờ khai thuế</title>
<style>
{CSS}
{CSS_NTDT}
body {{
  background-color: {background};
  margin: 0;
  padding: 24px 16px;
  min-width: 960px;
  box-sizing: border-box;
  font-family: "Times New Roman", Times, serif;
  display: flex;
  justify-content: center;
}}
.paper-sheet {{
  background: #ffffff;
  width: 100%;
  max-width: 900px;
  padding: 36px 40px;
  box-shadow: 0 4px 6px -1px rgba(0,0,0,.1), 0 2px 4px -1px rgba(0,0,0,.06);
  border-radius: 4px;
  box-sizing: border-box;
  min-height: 1000px;
}}
@media print {{
  body {{ background: #fff; padding: 0; }}
  .paper-sheet {{ box-shadow: none; padding: 0; max-width: 100%; }}
}}
</style>
</head>
<body><div class="paper-sheet">{body}</div></body>
</html>"#
    )
}

fn fallback_page(xml: &str, background: &str) -> String {
    let pretty = xml.trim().replace("><", ">\n<");
    let escaped = pretty
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    wrap_page(
        &format!(
            r#"<pre style="white-space: pre-wrap; font-family: Menlo, Consolas, monospace; font-size: 12px; line-height: 1.45;">{escaped}</pre>"#
        ),
        background,
    )
}

#[cfg(test)]
mod tests {
    use super::fallback_page;

    #[test]
    fn the_fallback_page_escapes_and_wraps_the_xml() {
        let page = fallback_page(r#"<HSoThueDTu><a x="1">&</a></HSoThueDTu>"#, "#202124");
        assert!(page.contains("&lt;HSoThueDTu&gt;"));
        assert!(page.contains("&amp;"));
        assert!(!page.contains("<HSoThueDTu>"));
        assert!(page.contains("paper-sheet"));
        assert!(page.contains("background-color: #202124"), "{page}");
    }
}
