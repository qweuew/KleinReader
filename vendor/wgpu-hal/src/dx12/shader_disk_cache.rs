//! Klein: compiled shaders kept between runs, in the folder `KLEIN_SHADER_CACHE`
//! names. Compiling the renderer's own takes longer than all else at start-up.
//!
//! Nothing here can fail for the caller: a shader that cannot be read, or whose
//! file is damaged, is compiled again.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    string::String,
    vec::Vec,
};

const CHECK: usize = size_of::<u64>();

fn digest(parts: &[&[u8]]) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// Where a shader is kept: named by all that goes into compiling it.
pub(super) fn path(source: &str, entry_point: &str, stage: &str) -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("KLEIN_SHADER_CACHE")?);
    let parts = [source.as_bytes(), entry_point.as_bytes(), stage.as_bytes()];
    // Two digests make 128 bits: enough to go without comparing the source.
    let name: String = std::format!(
        "{:016x}{:016x}.dxbc",
        digest(&parts),
        digest(&[b"2", parts[0], parts[1], parts[2]])
    );

    Some(folder.join(name))
}

pub(super) fn load(path: &PathBuf) -> Option<Vec<u8>> {
    let mut file = fs::read(path).ok()?;
    let check = u64::from_le_bytes(file.get(..CHECK)?.try_into().ok()?);
    file.drain(..CHECK);

    (!file.is_empty() && check == digest(&[&file])).then_some(file)
}

pub(super) fn store(path: &PathBuf, shader: &[u8]) {
    // Written aside and moved into place: another window may be reading it.
    let aside = path.with_extension(std::format!("{}.tmp", std::process::id()));
    let mut file = digest(&[shader]).to_le_bytes().to_vec();
    file.extend_from_slice(shader);

    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }

    if fs::write(&aside, file).is_err() || fs::rename(&aside, path).is_err() {
        let _ = fs::remove_file(&aside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_shader_is_not_loaded() {
        let path = std::env::temp_dir().join(std::format!("klein-{}.dxbc", std::process::id()));

        store(&path, b"DXBC and so on");
        assert_eq!(load(&path).as_deref(), Some(&b"DXBC and so on"[..]));

        let mut file = fs::read(&path).unwrap();
        *file.last_mut().unwrap() ^= 1;
        fs::write(&path, &file).unwrap();
        assert_eq!(load(&path), None);

        fs::write(&path, &file[..3]).unwrap();
        assert_eq!(load(&path), None);

        fs::remove_file(&path).unwrap();
        assert_eq!(load(&path), None);
    }
}
