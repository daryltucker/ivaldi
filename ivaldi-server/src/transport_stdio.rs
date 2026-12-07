//! Stdio transport: the MCP JSON-RPC line loop.
//!
//! One JSON-RPC message per line in, one per line out. Formatting per the
//! session's response mode (MCP / OpenAI / Auto-detect); serialization
//! failures fall back to SERIALIZATION_FAILURE_RESPONSE rather than panic.

use crate::state::ServerState;
use crate::{protocol, response};
use ivaldi_core::response::ErrorDetail;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::{error, info, warn};

/// Emitted on the wire when a response itself fails to serialize: never panic mid-reply.
pub const SERIALIZATION_FAILURE_RESPONSE: &str = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"Internal error: response serialization failed"}}"#;

pub async fn run(
    state: ServerState,
    cli_args: ivaldi_server::Args,
    middleware: std::sync::Arc<crate::tools::middleware::Middleware>,
) -> anyhow::Result<()> {
    info!("Mode: MCP JSON-RPC via stdio (Async)");
    let stdin = tokio::io::stdin();
    let reader = BufReader::new(stdin);
    let mut lines = reader.lines();
    let mut stdout = tokio::io::stdout();

    let id_re = regex::Regex::new(r#""id"\s*:\s*(\d+|"[^"]+")"#).expect("static regex is valid");
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }

        let request: Value = match serde_json::from_str(&line) {
            Ok(req) => req,
            Err(e) => {
                // Log parse failure with context for ADT learning
                warn!(
                    error = %e,
                    input_length = line.len(),
                    input_preview = %if line.len() > 100 { &line[..100] } else { &line },
                    "JSON parse failed - possible Agent formatting error"
                );
                // Try to extract ID for error response (best effort)
                // Optimization: compile regex once, outside loop, or use static.
                // For now, moving it up or just cleaning logic.
                if let Some(captures) = id_re.captures(&line)
                    && let Some(id_match) = captures.get(1)
                {
                    let id_str = id_match.as_str();
                    let error_response = json!({
                        "jsonrpc": "2.0",
                        "id": serde_json::from_str::<serde_json::Value>(id_str).unwrap_or(json!(null)),
                        "error": {
                            "code": -32700,
                            "message": "Parse error",
                            "data": format!("Invalid JSON: {}", e)
                        }
                    });
                    let mut resp_str = serde_json::to_string(&error_response)
                        .unwrap_or_else(|_| SERIALIZATION_FAILURE_RESPONSE.to_string());
                    resp_str.push('\n');
                    let _ = stdout.write_all(resp_str.as_bytes()).await;
                    let _ = stdout.flush().await;
                }
                continue;
            }
        };

        let id = request.get("id").unwrap_or(&Value::Null).clone();
        let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let middleware = middleware.clone(); // Clone ARC
        let state_clone = state.clone();
        let cli_args_clone = cli_args.clone();

        tracing::trace!("About to process method: '{}' with id: {:?}", method, id);
        tokio::select! {
             result = async {
                match method {
                    "initialize" => protocol::handle_initialize(&request, &state_clone),
                    "notifications/initialized" => {
                        Ok(ivaldi_core::IvaldiResponse {
                            content: Some(json!({})),
                            is_error: false,
                            ui_diffs: vec![],
                            error: None,
                            advisory: vec![],
                        })
                    },
                    "tools/list" => protocol::handle_tools_list(&state_clone),
                    "tools/call" => {
                        protocol::handle_tools_call(&request, &state_clone, &cli_args_clone, &middleware).await
                    },
                    _ => {
                        if id.is_null() {
                            return Ok(ivaldi_core::IvaldiResponse {
                                content: Some(json!({})),
                                is_error: false,
                                ui_diffs: vec![],
                                error: None,
                                advisory: vec![],
                            });
                        }
                        Err("Method not found".to_string())
                    }
                }
             } => {
                 tracing::trace!("Method '{}' processed, result: {:?}", method, result.is_ok());
                 match result {
                      Ok(ivaldi_response) => {
                         if !id.is_null() && method != "notifications/initialized" {
                              // Format response based on mode using the formatter system
                               let is_error = ivaldi_response.is_error;
                              let current_mode = state_clone.response_mode();
                              tracing::trace!("Response mode detected: {:?}", current_mode);
                              let formatted_result = match *current_mode {
                                  ivaldi_server::cli::ResponseMode::Mcp => {
                                      // Use format_tool_response which handles both success/error and advisories
                                      Ok(response::mcp::format_tool_response(ivaldi_response))
                                  },
                                  ivaldi_server::cli::ResponseMode::Openai => {
                                      if is_error {
                                          // Use new OpenAI module for error formatting
                                          response::openai::format_error_response(ivaldi_response)
                                      } else {
                                          // Use new OpenAI module for success formatting
                                          response::openai::format_success_response(ivaldi_response)
                                      }
                                  },

                                  ivaldi_server::cli::ResponseMode::Auto => {
                                      // Try to detect the appropriate format
                                      if response::openai::detect_openai_request(&request) {
                                          if is_error {
                                              response::openai::format_error_response(ivaldi_response)
                                          } else {
                                              response::openai::format_success_response(ivaldi_response)
                                          }
                                      } else {
                                          // Fallback to MCP using new MCP module
                                          Ok(response::mcp::format_tool_response(ivaldi_response))
                                      }
                                  }
                             }.unwrap_or_else(|_| {
                                 json!({ "error": { "message": "Formatting error", "type": "formatting_error" } })
                             });

                             // ALL response modes use JSON-RPC envelope for stdio MCP transport
                             // The response mode only affects what goes INSIDE the result field
                             // DEFENSIVE: Bypass wrapping if the result is already a full JSON-RPC envelope
                             let response_to_send = if formatted_result.get("jsonrpc").is_some() {
                                 formatted_result
                             } else {
                                 json!({
                                     "jsonrpc": "2.0",
                                     "id": id,
                                     "result": formatted_result
                                 })
                             };

                            let mut response_string = serde_json::to_string(&response_to_send)
                                .unwrap_or_else(|_| SERIALIZATION_FAILURE_RESPONSE.to_string());
                            response_string.push('\n');
                            if let Err(e) = stdout.write_all(response_string.as_bytes()).await {
                                error!(error = %e, "Failed to write to stdout");
                                break;
                            }
                            let _ = stdout.flush().await;
                        }
                    },
                    Err(err) => {
                        if !id.is_null() {
                            // Format error response based on mode
                            let error_response = match *state_clone.response_mode() {
                                ivaldi_server::cli::ResponseMode::Openai => {
                                    // OpenAI mode: format error using direct OpenAI formatting
                                    let error_detail = ErrorDetail {
                                        code: "tool_error".to_string(),
                                        message: err.clone(),
                                        hint: None,
                                        context: None,
                                    };
                                    let ivaldi_error = ivaldi_core::IvaldiResponse {
                                        content: None,
                                        is_error: true,
                                        ui_diffs: vec![],
                                        error: Some(error_detail),
                                        advisory: vec![],
                                    };
                                    response::openai::format_error_response(ivaldi_error)
                                        .unwrap_or_else(|_| {
                                            json!({ "error": { "message": err, "type": "formatting_error" } })
                                        })
                                },
                                _ => {
                                    // MCP mode: standard JSON-RPC error
                                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": err } })
                                }
                            };

                            let mut response_string = serde_json::to_string(&error_response)
                        .unwrap_or_else(|_| SERIALIZATION_FAILURE_RESPONSE.to_string());
                            response_string.push('\n');
                            let _ = stdout.write_all(response_string.as_bytes()).await;
                            let _ = stdout.flush().await;
                        }
                    }
                }
            }
            _ = tokio::signal::ctrl_c() => {
                info!("Received SIGINT, shutting down stdio loop...");
                break;
            }
        }
    }
    Ok(())
}
