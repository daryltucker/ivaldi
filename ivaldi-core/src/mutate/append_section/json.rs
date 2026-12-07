//! JSON branch: structural appends are served by edit_file --query since
//! vecq v1.1.1 made JSON spans surgical (edit_json retired).

use super::{AppendResult, AppendToSectionArgs, InsertPosition};
use crate::IvaldiResponse;
use crate::error::IvaldiError;
use crate::undo::Journal;
use serde_json::Value;

/// Append to JSON section
pub(super) async fn append(
    content: &str,
    _root: &std::path::Path,
    args: AppendToSectionArgs,
    _journal: &Journal,
) -> IvaldiResponse<AppendResult> {
    // JSON appends need parse + insertion-point logic

    let json: Value = match serde_json::from_str(content) {
        Ok(j) => j,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Serialization(e)),
    };

    // For simplicity, assume we're appending to an array or object
    // This is a basic implementation - could be extended
    let _insert_position = match args.position {
        InsertPosition::End => {
            if let Some(arr) = json.as_array() {
                arr.len()
            } else {
                return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
                    "JSON append_to_section only supports arrays for now".to_string(),
                ));
            }
        }
        _ => {
            return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
                "JSON append_to_section only supports 'end' position for arrays".to_string(),
            ));
        }
    };

    // Placeholder: JSON structural appends are served by edit_file --query
    // (vecq JSON spans are surgical as of v1.1.1; edit_json was retired)
    IvaldiResponse::from_error(IvaldiError::InvalidArgument(
        "JSON append_to_section not implemented. Use edit_file with a query selector (.pairs[]/.objects[]) for JSON operations."
            .to_string(),
    ))
}
