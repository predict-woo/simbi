//! Converts a document to Markdown, for the Codex thread that adds files to a note. Its
//! instructions (`crates/core/instructions/ingest.md`) say how to call it, and copies of them
//! that users have edited do too, so the arguments must not change.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs};

use anydoc::Format;
use anyhow::{Context as _, bail};

const USAGE: &str = "usage: anydoc <file> [-f format] [-o out.md] [--assets folder]";

#[derive(Debug, Default, PartialEq)]
struct Arguments {
    input: PathBuf,
    /// Otherwise the content tells, or else the name.
    format: Option<String>,
    /// Otherwise the Markdown is printed.
    output: Option<PathBuf>,
    /// Where embedded pictures go.
    assets: Option<PathBuf>,
}

impl Arguments {
    fn parse(arguments: impl IntoIterator<Item = OsString>) -> anyhow::Result<Self> {
        let mut parsed = Self::default();
        let mut input = None;
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().context(USAGE);
            match argument.to_str() {
                Some("-f" | "--format") => parsed.format = Some(value()?.to_string_lossy().into_owned()),
                Some("-o" | "--output") => parsed.output = Some(value()?.into()),
                Some("--assets") => parsed.assets = Some(value()?.into()),
                _ => input = Some(argument.into()),
            }
        }
        parsed.input = input.context(USAGE)?;
        Ok(parsed)
    }
}

fn main() -> anyhow::Result<()> {
    let arguments = Arguments::parse(env::args_os().skip(1))?;
    let markdown = convert(&arguments)?;
    match &arguments.output {
        Some(output) => fs::write(output, markdown).with_context(|| format!("can't write {}", output.display()))?,
        None => print!("{markdown}"),
    }
    Ok(())
}

/// Returns the Markdown, and writes the embedded pictures if they are wanted.
fn convert(Arguments { input, format, assets, .. }: &Arguments) -> anyhow::Result<String> {
    let bytes = fs::read(input).with_context(|| format!("can't read {}", input.display()))?;
    let format = match format {
        Some(name) => Format::from_extension(name).with_context(|| format!("unknown format: {name}"))?,
        None => match Format::from_bytes(&bytes).or_else(|| Format::from_path(input)) {
            Some(format) => format,
            None => bail!("{} is in no format that can be converted", input.display()),
        },
    };
    if let Some(folder) = assets {
        write_assets(&bytes, format, input, folder)?;
    }
    Ok(anydoc::to_markdown_bytes(&bytes, format)?)
}

fn write_assets(bytes: &[u8], format: Format, input: &Path, folder: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(folder).with_context(|| format!("can't create {}", folder.display()))?;
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    for asset in anydoc::to_document(bytes, format)?.assets {
        let extension: String = match asset.media_type.split_once('/') {
            Some(("image", kind)) => kind.chars().filter(char::is_ascii_alphanumeric).collect(),
            _ => "bin".into(),
        };
        fs::write(folder.join(format!("{stem}-{}.{extension}", asset.id.0)), &asset.bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> anyhow::Result<Arguments> {
        Arguments::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn it_takes_the_arguments_the_instructions_mention() {
        let arguments = parse(&["files/report.docx", "-o", "context/report.docx.md", "--assets", "/tmp/a"]).unwrap();
        let expected = Arguments {
            input: "files/report.docx".into(),
            format: None,
            output: Some("context/report.docx.md".into()),
            assets: Some("/tmp/a".into()),
        };
        assert_eq!(arguments, expected);
        assert!(parse(&[]).is_err());
        assert!(parse(&["report.docx", "-o"]).is_err());
    }

    #[test]
    fn a_table_becomes_markdown() {
        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join("people.csv");
        fs::write(&input, "Name,Age\nJae,31\n").unwrap();
        let markdown = convert(&Arguments { input, ..Arguments::default() }).unwrap();
        assert!(markdown.contains("| Jae"), "{markdown}");
    }
}
