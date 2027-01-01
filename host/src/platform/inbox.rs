//! Hands devices that offered their screen at pairing to the viewer app (`client`), a separate
//! program: one small file each in `<client config dir>/inbox`, which it imports and deletes.

use proto::link::PairLink;
use std::path::PathBuf;

/// `dir` = where the viewer keeps client.json.
pub fn save(dir: PathBuf, offer: &PairLink) -> bool {
    let Some((id, _)) = &offer.grant else { return false };
    let file = dir.join("inbox").join(format!("{}.link", proto::pair::hex(id)));
    match super::sys::write_private(&file, offer.encode().as_bytes()) {
        Ok(()) => true,
        Err(e) => {
            crate::state::log(format!("cannot save {}: {e}", offer.name));
            false
        }
    }
}
