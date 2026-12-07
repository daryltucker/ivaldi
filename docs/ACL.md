# Access Control Lists (ACL) in Ivaldi

Ivaldi uses [Cedar Policy](https://www.cedarpolicy.com/) to refuse specific file changes and commands.

## ALLOW ALL by Default

By default, Ivaldi operates in an **ALLOW ALL** state: if your project has no `.ivaldi/policies/` directory, every tool call is permitted.

This design ensures a smooth out-of-the-box experience while allowing you to lock down specific high-risk tools as needed.

## Disabling specific tools

To restrict access, create a `.cedar` file in your project's `.ivaldi/policies/` directory (e.g., `.ivaldi/policies/restrictions.cedar`) and use `forbid` rules.

### Example: Disabling Command Execution (`exec`)

The most common security requirement is to prevent agents from running arbitrary shell commands. In Ivaldi, shell commands are handled by the `run_command` tool, whose action is `exec`.

To disable it entirely, add the following rule to your policy file:

```cedar
forbid(
    principal,
    action == Action::"exec",
    resource
);
```

### Disabling Multiple Tools

You can forbid several actions in one rule:

```cedar
forbid(
    principal,
    action in [Action::"exec", Action::"write_file", Action::"edit_file"],
    resource
);
```

### Protecting one file

The resource of a file action is the file's absolute path:

```cedar
forbid(
    principal,
    action in [Action::"write_file", Action::"edit_file", Action::"edit_files"],
    resource == Resource::"/home/you/project/.env"
);
```

## Gated Actions

These are the actions a policy can refuse. Every file a call touches is checked (each file of an `edit_files` batch, each file a `rename_symbol` rewrites).

| Action ID | Tool | Resource |
|-----------|------|----------|
| `write_file` | `write_file` | `Resource::"<absolute path>"` |
| `edit_file` | `edit_file` | `Resource::"<absolute path>"` |
| `edit_files` | `edit_files` | `Resource::"<absolute path>"` |
| `rename_symbol` | `rename_symbol` | `Resource::"<absolute path>"` |
| `toggle_checkbox` | `toggle_checkbox` | `Resource::"<absolute path>"` |
| `append_to_section` | `append_to_section` | `Resource::"<absolute path>"` |
| `undo` | `undo` | `Resource::"<absolute path>"` |
| `exec` | `run_command` | `Command::"<command>"` |

The read-only tools (`find_files`, `list_dir`, `tree`, `read_file`, `read_files`, `analyze_dir`, `analyze_file`, `slice_codebase`, `search_code`, `search_text`, `trace_symbol`, `git_read`, `read_syslogs`) and the session tools are not gated: a `forbid` naming them has no effect. Every path, read or write, is still confined to the root (`IVALDI_ROOT`, else the project).

## Policy Enforcement Logic

1. **Explicit Forbid**: If any policy contains a `forbid` rule that matches the request, access is **Denied**.
2. **Explicit Permit**: If a policy contains a `permit` rule that matches, access is **Allowed**.
3. **Default Permit**: If no files are present, or no rules match, Ivaldi injects a base `permit(principal, action, resource);` rule.

Since `forbid` always takes precedence over `permit` in Cedar, your `forbid` rules are always respected.

4. **Fail-closed**: an evaluation error refuses the call (it never falls through to permit), for every gated action above.
5. **Fail-closed at load**: a policy directory that exists but whose policy set will not load (a malformed `.cedar` file, an unreadable file) refuses server startup — the process exits non-zero and the error names the policy directory and the offending file. One garbage file never disables the rest of the set, and a declared restriction is never silently ignored. "No policy directory → permit-all" (rule 3) is the documented default and is unaffected.

A refusal is the error code `policy_deny` with the context `{"policy":"cedar-denied"}`.
