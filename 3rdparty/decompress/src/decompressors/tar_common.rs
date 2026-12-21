use std::borrow::Cow;
use std::{
    fs::{self},
    io::{self, BufReader, Read},
    path::{Component, Path, PathBuf},
};

use crate::decompressors::utils::normalize_mode;
use crate::{DecompressError, ExtractOpts};
use tar::Archive;

pub fn tar_list(out: &mut Archive<Box<dyn Read>>) -> Result<Vec<String>, DecompressError> {
    Ok(out
        .entries()?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .map(tar::Entry::path)
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>())
}

pub fn tar_extract(
    out: &mut Archive<Box<dyn Read>>,
    to: &Path,
    opts: &ExtractOpts,
) -> Result<Vec<String>, DecompressError> {
    let mut files = vec![];
    if !to.exists() {
        fs::create_dir_all(to)?;
    }

    // alternative impl: just unpack, and then mv everything back X levels
    for entry in out.entries()? {
        let entry = entry?;
        let filepath = entry.path()?;

        // strip prefixed components. this can be 0 parts, in which case strip does not happen.
        // it's done for when archives contain an enclosing folder
        let filepath = filepath.components().skip(opts.strip).collect::<PathBuf>();

        // never write outside of the target folder
        if filepath
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(..)))
        {
            continue;
        }
        let filepath = filepath
            .components()
            .filter(|c| matches!(c, Component::Normal(..)))
            .collect::<PathBuf>();

        // because we potentially stripped a component, we may have an empty path, in which case
        // the joined target will be identical to the target folder
        // we take this approach to avoid hardcoding a check against empty ""
        let outpath = to.join(filepath);
        if to == outpath {
            continue;
        }

        if !(opts.filter)(outpath.as_path()) {
            continue;
        }

        let outpath: Cow<'_, Path> = (opts.map)(outpath.as_path());

        // links and devices have no contents, extracting them would create empty files
        if entry.header().entry_type().is_file() {
            if let Some(p) = outpath.parent() {
                if !p.exists() {
                    fs::create_dir_all(p)?;
                }
            }

            let mut outfile = fs::File::create(&outpath)?;

            #[cfg(unix)]
            let h = entry.header().mode();

            io::copy(&mut BufReader::new(entry), &mut outfile)?;
            files.push(outpath.to_string_lossy().to_string());

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(mode) = h {
                    let mode = normalize_mode(mode);
                    fs::set_permissions(&outpath, fs::Permissions::from_mode(mode))?;
                }
            }
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ExtractOptsBuilder;

    fn append(builder: &mut tar::Builder<Vec<u8>>, name: &str, kind: tar::EntryType) {
        let data: &[u8] = if kind.is_file() { b"data" } else { b"" };
        let mut header = tar::Header::new_gnu();
        // set_path refuses "..", so write the raw name like a hostile archive would
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder.append(&header, data).unwrap();
    }

    #[test]
    fn extracts_only_regular_files_inside_the_target() {
        let root = std::env::temp_dir().join(format!("decompress_tar_{}", std::process::id()));
        let to = root.join("out");

        let mut builder = tar::Builder::new(Vec::new());
        append(&mut builder, "./usr/lib/a.dylib", tar::EntryType::Regular);
        append(&mut builder, "../escaped", tar::EntryType::Regular);
        append(&mut builder, "./usr/lib/link.dylib", tar::EntryType::Symlink);
        let data = builder.into_inner().unwrap();

        let reader: Box<dyn Read> = Box::new(io::Cursor::new(data));
        let opts = ExtractOptsBuilder::default().build().unwrap();
        let files = tar_extract(&mut Archive::new(reader), &to, &opts).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!(fs::read(to.join("usr/lib/a.dylib")).unwrap(), b"data");
        assert!(!to.join("usr/lib/link.dylib").exists());
        assert!(!root.join("escaped").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
