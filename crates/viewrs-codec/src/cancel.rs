use crate::{CancelToken, DecodeError};

pub(crate) fn check_cancelled(cancel: &CancelToken) -> Result<(), DecodeError> {
    if cancel.is_cancelled() {
        Err(DecodeError::Cancelled)
    } else {
        Ok(())
    }
}
