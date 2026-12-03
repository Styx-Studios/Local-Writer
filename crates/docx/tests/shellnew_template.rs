//! Explorer's New › Local Writer Document (Windows): the MSI installs `packaging/windows/new-document.docx`
//! and points the `.docx` ShellNew entry of the `LocalWriter.Document` ProgId at it. Explorer copies
//! that file as is, so it has to be a valid, empty document this reader opens.

const TEMPLATE: &[u8] = include_bytes!("../../../packaging/windows/new-document.docx");
const WXS: &str = include_str!("../../../packaging/windows/localwriter.wxs");

#[test]
fn the_new_document_template_opens_empty() {
    let doc = localwriter_docx::read(TEMPLATE).expect("the New-menu template opens");
    assert_eq!(doc.plain_text(localwriter_doc::StoryRef::Body).trim(), "", "the template has no text");
}

#[test]
fn the_template_carries_no_author_or_date() {
    let doc = localwriter_docx::read(TEMPLATE).expect("the New-menu template opens");
    let core = format!("{:?}", doc.core);
    for leak in ["Local Writer User", "2026-", "lastModifiedBy"] {
        assert!(!core.contains(leak), "the template's properties hold {leak:?}: {core}");
    }
}

#[test]
fn the_installer_registers_the_new_menu_entry() {
    assert!(
        WXS.contains(r#"Key="Software\Classes\.docx\LocalWriter.Document\ShellNew" Name="FileName" Value="[#LocalWriterNewDocument]""#),
        "the .docx ShellNew entry of LocalWriter.Document is missing from localwriter.wxs"
    );
    assert!(
        WXS.contains(r#"<File Id="LocalWriterNewDocument" Source="$(sys.SOURCEFILEDIR)new-document.docx""#),
        "the template file the ShellNew entry points at is not installed"
    );
    assert!(
        WXS.contains(r#"<ProgId Id="LocalWriter.Document" Description="Local Writer Document" />"#),
        "Explorer names the New entry after the ProgId's description"
    );
}
