//! Code branch: struct/function-bounded sections (Rust/Go today).

use super::{AppendResult, AppendToSectionArgs, SectionBounds, SectionType};
use crate::IvaldiResponse;
use crate::error::IvaldiError;
use crate::mutate::edit::edit_file;
use crate::mutate::types::EditFileArgs;
use crate::observe::vecq::parse_with_spans;
use crate::undo::Journal;
use serde_json::Value;
use vecq::FileType;

/// Append to code section (struct, function, etc.)
pub(super) async fn append(
    content: &str,
    file_type: FileType,
    root: &std::path::Path,
    args: AppendToSectionArgs,
    journal: &Journal,
) -> IvaldiResponse<AppendResult> {
    let json = match parse_with_spans(content, file_type).await {
        Ok(j) => j,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Internal(format!(
                "Failed to parse code: {}",
                e
            )));
        }
    };

    // Find the code section bounds
    let Some(section_name) = args.section.name() else {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
            "Code sections are addressed by name (a struct or function), not a heading path: {:?}",
            args.section.display()
        )));
    };
    let bounds = match find_code_section_bounds(&json, section_name, file_type) {
        Ok(b) => b,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Query(e)),
    };

    // For code, we typically want to append before the closing brace/bracket
    let insert_line = bounds.end_line - 1;

    // Prepare content with proper indentation
    let indented_content = prepare_code_content(&args.content, content, insert_line);

    // Perform the insertion
    let edit_args = EditFileArgs {
        anchor: None,
        path: args.path.clone(),
        query: None,
        section: None,
        grep: None,
        replacement: format!("\n{}", indented_content),
        from_line: Some(insert_line),
        to_line: Some(insert_line),
        preview: false,
    };

    let edit_result = edit_file(root, edit_args, journal).await;

    match edit_result {
        IvaldiResponse {
            is_error: false,
            content: Some(_),
            ..
        } => {
            let result = AppendResult {
                path: args.path,
                section: args.section,
                inserted_at_line: insert_line,
                section_bounds: bounds,
                content_length: args.content.len(),
            };
            IvaldiResponse::success(result)
        }
        _ => IvaldiResponse {
            is_error: edit_result.is_error,
            content: None,
            ui_diffs: Vec::new(),
            advisory: edit_result.advisory,
            error: edit_result.error,
        },
    }
}

/// Find bounds of a code section (struct, function, etc.)
fn find_code_section_bounds(
    json: &Value,
    section_name: &str,
    file_type: FileType,
) -> Result<SectionBounds, String> {
    match file_type {
        FileType::Rust | FileType::Go => {
            // Look for structs first
            if let Some(structs) = json.get("structs").and_then(|v| v.as_array()) {
                for struct_def in structs {
                    if struct_def
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|n| n == section_name)
                    {
                        let start_line = struct_def
                            .get("line_start")
                            .and_then(|v| v.as_u64())
                            .ok_or("Struct missing line_start")?
                            as usize;
                        let end_line = struct_def
                            .get("line_end")
                            .and_then(|v| v.as_u64())
                            .ok_or("Struct missing line_end")?
                            as usize;

                        return Ok(SectionBounds {
                            start_line,
                            end_line,
                            section_type: SectionType::CodeStruct,
                        });
                    }
                }
            }

            // Look for functions
            if let Some(functions) = json.get("functions").and_then(|v| v.as_array()) {
                for func in functions {
                    if func
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|n| n == section_name)
                    {
                        let start_line = func
                            .get("line_start")
                            .and_then(|v| v.as_u64())
                            .ok_or("Function missing line_start")?
                            as usize;
                        let end_line = func
                            .get("line_end")
                            .and_then(|v| v.as_u64())
                            .ok_or("Function missing line_end")?
                            as usize;

                        return Ok(SectionBounds {
                            start_line,
                            end_line,
                            section_type: SectionType::CodeFunction,
                        });
                    }
                }
            }
        }
        _ => {
            return Err(format!(
                "Code section finding not implemented for {:?}",
                file_type
            ));
        }
    }

    Err(format!("Section '{}' not found", section_name))
}

/// Prepare code content with proper indentation
pub(super) fn prepare_code_content(
    content: &str,
    file_content: &str,
    insert_line: usize,
) -> String {
    let lines: Vec<&str> = file_content.lines().collect();
    if insert_line >= lines.len() {
        return content.to_string();
    }

    // Get indentation from the context line (usually the closing brace)
    let context_line = lines[insert_line - 1]; // Convert to 0-based
    let _base_indent = context_line.len() - context_line.trim_start().len();

    // For struct fields, we want the same level as other fields
    // Look for existing field indentation by checking a few lines back
    let field_indent = find_field_indentation(file_content, insert_line);

    content
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                line.to_string()
            } else {
                format!("{}{}", " ".repeat(field_indent), line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Find the indentation level used for fields in a struct
fn find_field_indentation(file_content: &str, insert_line: usize) -> usize {
    let lines: Vec<&str> = file_content.lines().collect();

    // Look backwards from insert line to find existing field indentation
    for i in (0..insert_line.saturating_sub(1)).rev() {
        let line = lines[i].trim();
        if line.contains(':') && line.ends_with(',') {
            // This looks like a struct field
            let full_line = lines[i];
            return full_line.len() - full_line.trim_start().len();
        }
    }

    // Default to 4 spaces if we can't find existing fields
    4
}
