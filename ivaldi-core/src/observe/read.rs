//! The Telescope: `FsObserver::read_file` — blast shields (size, binary),
//! selector dispatch (section/query > grep > lines), smart truncation and the
//! IVALDI_MAX_CONTENT cap.

use super::selectors::{read_with_grep, read_with_query};
use super::{FileContent, FsObserver, Observer, ReadFileArgs, ReadInfo};
use crate::{AdvisoryMessage, IvaldiResponse};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};

impl Observer for FsObserver {
    fn read_file(args: ReadFileArgs) -> IvaldiResponse<FileContent> {
        use crate::error::IvaldiError;
        let path = &args.path;
        let metadata = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) => {
                // The sibling-typo hint borrows the error; build it first.
                let hint = crate::heuristics::SiblingTyposHint::apply(path, &e);
                // The error names the file. A bare "No such file or
                // directory (os error 2)" told the agent nothing about
                // which path it had wrong.
                let error = match e.kind() {
                    std::io::ErrorKind::NotFound => IvaldiError::FileNotFound(path.clone()),
                    std::io::ErrorKind::PermissionDenied => {
                        IvaldiError::PermissionDenied(path.clone())
                    }
                    _ => IvaldiError::Io(std::io::Error::new(
                        e.kind(),
                        format!("{}: {}", path.display(), e),
                    )),
                };
                let mut response = IvaldiResponse::from_error(error);

                if let Some(h) = hint {
                    response = response.with_advisory(h);
                }

                return response;
            }
        };

        // 1. SAFETY: Size Limit (10MB)
        const MAX_SIZE: u64 = 10 * 1024 * 1024;
        if metadata.len() > MAX_SIZE && !args.force {
            return IvaldiResponse::from_error(IvaldiError::FileTooLarge(path.to_path_buf()));
        }

        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
        };
        let mut reader = BufReader::new(file);

        // 2. SAFETY: Binary Check (Peek first 1024 bytes)
        let mut buffer = [0; 1024];
        let bytes_read = reader.read(&mut buffer).unwrap_or(0); // Ignore errors here, just checking

        let null_count = buffer[..bytes_read].iter().filter(|&&b| b == 0).count();
        // Heuristic: If > 0 null bytes in first 1KB, it's likely binary.
        // Some text encodings (UTF-16) generally have nulls, but for source code (UTF-8) zero nulls is expected.
        if null_count > 0 && !args.force {
            return IvaldiResponse::from_error(IvaldiError::BinaryDetected(path.to_path_buf()));
        }

        // Reset cursor
        if let Err(e) = reader.seek(SeekFrom::Start(0)) {
            return IvaldiResponse::from_error(IvaldiError::Io(e));
        }

        // 3. READING & TRUNCATION
        // Read full content into buffer (protected by MAX_SIZE check above)
        let mut content_buffer = Vec::new();
        if let Err(e) = reader.read_to_end(&mut content_buffer) {
            return IvaldiResponse::from_error(IvaldiError::Io(e));
        }

        let full_string = if args.force {
            String::from_utf8_lossy(&content_buffer).to_string()
        } else {
            match String::from_utf8(content_buffer) {
                Ok(s) => s,
                Err(e) => {
                    return IvaldiResponse::from_error(IvaldiError::Internal(format!(
                        "Invalid UTF-8 sequence: {}",
                        e
                    )));
                }
            }
        };

        // 4. SELECTOR DISPATCH: section/query > grep > lines
        // Query selector (AST-based extraction via vecq), optionally scoped
        // to a Markdown section; a section alone is the section's text.
        if args.query.is_some() || args.section.is_some() {
            return read_with_query(
                &full_string,
                path,
                args.query.as_deref(),
                args.section.as_deref(),
            );
        }

        // Grep selector (regex pattern matching)
        if let Some(pattern) = &args.grep {
            let context = args.context_lines.unwrap_or(2);
            return read_with_grep(&full_string, path, pattern, context);
        }

        // 5. LINE-RANGE PROCESSING (existing behavior)
        let all_lines: Vec<&str> = full_string.lines().collect();

        let total_lines = all_lines.len();
        let from = args.from_line.unwrap_or(1).max(1) - 1; // 0-indexed start
        let to = args.to_line.unwrap_or(total_lines).min(total_lines);

        // Logic check: if from > to, simple error or empty?
        if from >= total_lines && total_lines > 0 {
            return IvaldiResponse::success(FileContent {
                path: path.to_path_buf(),
                content: String::new(),
                info: ReadInfo {
                    lines_total: total_lines,
                    lines_returned: 0,
                    truncated: false,
                    is_binary: false,
                },
            })
            .with_advisory(AdvisoryMessage::tool_warn(
                "Start line is beyond end of file.",
            ));
        }

        let mut final_content = String::new();
        let mut truncated = false;
        let mut advisory = None;

        if args.from_line.is_some() || args.to_line.is_some() {
            // Explicit range
            let end_idx = to.min(total_lines);
            for line in all_lines.iter().take(end_idx).skip(from) {
                final_content.push_str(line);
                final_content.push('\n');
            }
        } else {
            // No range specified - Smart Truncation
            const MAX_LINES: usize = 1000;
            if total_lines > MAX_LINES && !args.force {
                truncated = true;
                // Head (500)
                for line in all_lines.iter().take(500) {
                    final_content.push_str(line);
                    final_content.push('\n');
                }
                final_content.push_str("\n... [ TRUNCATED ] ...\n");
                // Tail (500)
                for line in all_lines.iter().skip(total_lines.saturating_sub(500)) {
                    final_content.push_str(line);
                    final_content.push('\n');
                }

                // Name the MCP parameters: `--from/--to` are the CLI's
                // flags and do not exist over the wire.
                advisory = Some(AdvisoryMessage::tool_warn(format!(
                    "File truncated ({} lines). Showing head (500) and tail (500). Use from_line/to_line for a range, query for an element, or section for a Markdown section.",
                    total_lines
                )));
            } else {
                // Full read
                final_content = full_string; // Use original string if no truncation needed
            }
        }

        // Trim last newline if added? No, keep it faithful.

        let lines_returned = final_content.lines().count(); // approximate

        // Apply IVALDI_MAX_CONTENT cap to content
        let final_content_bytes = final_content.len();
        let effective_limit = if let Some(max_content) = std::env::var("IVALDI_MAX_CONTENT")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
        {
            let agent_limit = if args.limit > 0 {
                args.limit
            } else {
                max_content
            };
            std::cmp::min(agent_limit, max_content)
        } else if args.limit > 0 {
            args.limit
        } else {
            final_content_bytes
        };

        if effective_limit > 0 && final_content_bytes > effective_limit {
            final_content.truncate(effective_limit);
            truncated = true;
            if args.limit > 0 && final_content_bytes > args.limit {
                advisory = Some(AdvisoryMessage::tool_warn(format!(
                    "Content truncated to {} bytes (limit parameter)",
                    effective_limit
                )));
            } else {
                advisory = Some(AdvisoryMessage::tool_warn(format!(
                    "Content truncated to {} bytes (IVALDI_MAX_CONTENT cap)",
                    effective_limit
                )));
            }
        }

        let mut response = IvaldiResponse::success(FileContent {
            path: path.to_path_buf(),
            content: final_content,
            info: ReadInfo {
                lines_total: total_lines,
                lines_returned,
                truncated,
                is_binary: false,
            },
        });

        if let Some(adv) = advisory {
            response = response.with_advisory(adv);
        }

        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_read_readme() {
        // Need to find README.md relative to current dir during test
        // Cargo tests run in the crate root (ivaldi-core)
        // README.md is in project root (../README.md)
        let path = PathBuf::from("../README.md");
        if !path.exists() {
            // Try current dir just in case
            let path = PathBuf::from("README.md");
            if !path.exists() {
                return; // skip if can't find it
            }
        }

        let args = ReadFileArgs {
            path: PathBuf::from("../README.md"),
            ..Default::default()
        };
        let response = FsObserver::read_file(args);
        assert!(
            !response.is_error,
            "Response should not be an error: {:?}",
            response.error
        );
        let content = response.content.expect("Response should have content");
        assert!(!content.content.is_empty(), "Content should not be empty");
        assert!(
            content.info.lines_total > 0,
            "Should have more than 0 lines"
        );
    }
}
