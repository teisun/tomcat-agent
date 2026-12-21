# Tool Catalog

> This file is generated from `src/core/tools/contract/catalog.rs`.
> Run `UPDATE_TOOL_CATALOG=1 cargo run --bin gen-tool-catalog` after catalog changes.
> `checkpoint` / `restore` 不在 tool catalog 中：它们是 `tomcat chat` 的本地斜杠命令（`/ckpt`、`/restore`），由 chat 层直接处理，不暴露给 LLM 作为工具。

## Filesystem

### `read`

- Label: Read
- Category: `filesystem`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `read file text utf-8 inspect`

Read a UTF-8 text file. Read a file before editing it. Use list_dir for directories; binary or non-UTF-8 files return a structured hint with the detected first bytes instead of a raw decode error. A wide read costs the same round trip as a narrow one, so when you are new to a file read a window that actually covers it rather than paging through it 40 lines at a time. Use `paths` to read several files in one call.

Guidelines:
- Use read to inspect a file before editing it.
- When you point to code in a reply, cite it as a clickable `path:line` reference.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute or relative file path to read as UTF-8 text. Provide exactly one of `path` or `paths`."
    },
    "paths": {
      "type": "array",
      "minItems": 1,
      "maxItems": 10,
      "description": "Read several files in one call. Mutually exclusive with `path`. Entries are read in order and share one output budget; anything that does not fit is reported as SKIPPED with a resume call rather than dropped silently. Returned windows enter model context in full; compaction may later persist older large results.",
      "items": {
        "type": "object",
        "properties": {
          "path": {
            "type": "string",
            "description": "File to read."
          },
          "offset": {
            "type": "integer",
            "minimum": 1,
            "description": "Optional 1-based start line for this entry."
          },
          "limit": {
            "type": "integer",
            "minimum": 1,
            "maximum": 10000,
            "description": "Optional max lines for this entry."
          }
        },
        "required": [
          "path"
        ]
      }
    },
    "offset": {
      "type": "integer",
      "minimum": 1,
      "description": "Optional 1-based line to start from. Defaults to 1."
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 10000,
      "description": "Optional max lines to return (default 2000). On overflow the result appends a resume hint with the next offset."
    },
    "line_numbers": {
      "type": "boolean",
      "description": "Render `cat -n` style line numbers (default true). Applies to every entry when using `paths`. These prefixes are display-only — do not paste `  N\\t...` into edit.old_content."
    },
    "hashline": {
      "type": "boolean",
      "description": "Render each line as `{line}#{2-char hash}:{content}` for use with hashline_edit. Display-only prefix — do not paste into edit.old_content. Mutually exclusive with line_numbers (hashline wins). Default false."
    }
  },
  "required": []
}
```

### `load_skill`

- Label: Load Skill
- Category: `filesystem`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `load skill body attachment by name`

Load one skill body by its declared name instead of guessing a file path. Use this after reading `<available_skills>` when a skill's full instructions are needed. Required `name` selects the skill; optional `file` reads a relative attachment inside the same skill directory. The read still goes through the permission gate, and reviewer/verifier contexts may reject this tool.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "name": {
      "type": "string",
      "description": "Skill 名称（来自 <available_skills> 的 name 字段）。"
    },
    "file": {
      "type": [
        "string",
        "null"
      ],
      "description": "技能目录下的相对附件路径；省略或 null 表示读取主 SKILL.md 正文。"
    }
  },
  "required": [
    "name"
  ]
}
```

### `write`

- Label: Write File
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `true`
- Search hint: `write create overwrite file`

Create or overwrite a file at an authorized path. Use this for new files or complete rewrites when the final content is known; prefer edit for small surgical changes. Writes may require user confirmation and are audited.

Guidelines:
- Use write only for new files or complete rewrites; prefer edit for small changes to existing files.
- Make file changes with the edit/write tools directly; never print a code block pretending to edit a file.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute or relative file path to create or overwrite."
    },
    "content": {
      "type": "string",
      "description": "Full file content to write."
    },
    "overwrite": {
      "type": "boolean",
      "description": "Whether an existing file may be overwritten. Defaults to false."
    }
  },
  "required": [
    "path",
    "content"
  ]
}
```

### `edit`

- Label: Edit File
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `true`
- Search hint: `edit replace old_content new_content file`

Edit one existing text file with exactly `{ path, edits }`. Each segment has mode `replace` (default), `insert_before`, or `insert_after`: insert modes keep `old_content` as an anchor and preserve it. Each segment matches the file's ORIGINAL snapshot (no chained matching). Without `replace_all: true` a segment must match exactly once, else the call returns an Ambiguous error; use `replace_all: true` only when you intentionally want every occurrence changed. A successful result includes a bounded, numbered current view around changed ranges; use that exact text for a following edit, or read again if the next target is not shown. For multiple independent files, issue multiple edit calls in the SAME tool round. Read the file first (a fresh read stamp is required; mtime/size mismatch returns a Stale error). old_content must be a small, unique, continuous exact excerpt; do not combine distant text. Do NOT include `cat -n`/hashline display prefixes (`  N\t...` or `N#XX:...`) in `old_content`. Use write for new files; do not edit binary files.

Guidelines:
- Default file-edit workflow: read -> edit; prefer edit for prose and Markdown. old_content must be small, unique, exact, and one continuous excerpt—never join distant excerpts. A successful edit returns a bounded, numbered current view around its changes: use that current text for the next edit; if its target is not shown, read again first. For repeated short snippets or line-anchored code edits, use read(hashline=true) -> hashline_edit. hashline_edit may batch non-overlapping ranges from one original snapshot: every anchor is checked before a write, then spans apply bottom-up, so line-count changes do not shift other batch anchors. Prefer continuous ranges for reliability. For distant ranges, prefer edit; if hashline_edit is necessary, take a fresh hashline read covering every target immediately before the call and never mix anchors from separate reads. To modify text created by the batch, read again first. When changing multiple independent files, issue one edit call per file in the SAME tool round instead of serializing file by file.
- When copying from read output, never include display prefixes like `  N\t` or `N#XX:` in edit.old_content.
- Make file changes with the edit/write tools directly; never print a code block pretending to edit a file.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute or relative path to the one existing file to edit."
    },
    "edits": {
      "type": "array",
      "minItems": 1,
      "description": "One or more independent segments applied to this file's ORIGINAL snapshot. Overlapping spans are rejected.",
      "items": {
        "type": "object",
        "properties": {
          "old_content": {
            "type": "string",
            "description": "Exact existing text or insertion anchor (real file text; no read display prefixes)."
          },
          "new_content": {
            "type": "string",
            "description": "Replacement text, or text to insert for insert modes."
          },
          "mode": {
            "type": "string",
            "enum": [
              "replace",
              "insert_before",
              "insert_after"
            ],
            "description": "Defaults to replace. Insert modes preserve old_content as the anchor."
          },
          "replace_all": {
            "type": "boolean",
            "description": "Change every occurrence intentionally; defaults to false. Valid only with mode=replace."
          }
        },
        "required": [
          "old_content",
          "new_content"
        ],
        "additionalProperties": false
      }
    }
  },
  "required": [
    "path",
    "edits"
  ]
}
```

### `hashline_edit`

- Label: Hashline Edit File
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `true`
- Search hint: `hashline edit line anchor hash`

Edit a file using line-number + 2-char content-hash anchors. Call `read(hashline=true)` first, then pass the returned `<line>#<2char>` anchors here. Each segment's anchor must match the file's CURRENT content; if the line changed, the anchor no longer matches and the call returns HashMismatch for every invalid anchor (no write). Multiple non-overlapping segments use one original snapshot: all anchors validate before writing, then spans apply bottom-up, so line-count changes do not shift other batch anchors. Operations: `replace` (anchor -> lines), `insert` (insert `lines` BEFORE the anchor line), `delete` (anchor[..end] -> empty). Prefer normal `edit` for prose and Markdown; use this for repeated short snippets or strong line-level consistency. Prefer continuous ranges; for distant ranges, use a fresh hashline read covering every target. To modify text created by this batch, read again first. A fresh read stamp is still required.

Parameters:

```json
{
  "type": "object",
  "description": "Line-anchored edit. Call `read(hashline=true)` first, then pass the returned `<line>#<2char>` anchors here. Anchors are validated against the file's current content before any write; invalid anchors are all reported and no write occurs.",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute or relative file path to edit."
    },
    "edits": {
      "type": "array",
      "minItems": 1,
      "description": "Line-anchored operations applied against the CURRENT file content.",
      "items": {
        "type": "object",
        "properties": {
          "op": {
            "type": "string",
            "enum": [
              "replace",
              "insert",
              "delete"
            ],
            "description": "Edit operation kind."
          },
          "pos": {
            "type": "string",
            "description": "Start-line anchor `<1-based-line>#<2char-hash>` (e.g. `42#Ab`). For `insert`, content goes BEFORE this line."
          },
          "end": {
            "type": "string",
            "description": "Optional inclusive end-line anchor (replace/delete only). Defaults to `pos`."
          },
          "lines": {
            "type": "string",
            "description": "Replacement / insertion text (end multi-line text with a newline). Ignored by `delete`."
          }
        },
        "required": [
          "op",
          "pos"
        ],
        "additionalProperties": false
      }
    }
  },
  "required": [
    "path",
    "edits"
  ]
}
```

### `list_dir`

- Label: List Directory
- Category: `filesystem`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `list directory files`

List the immediate contents of an authorized directory (no recursion). Use it to discover nearby files before choosing read or edit; call it on subdirectories instead of guessing paths.

Guidelines:
- Only claim you can access directories you have successfully listed or read with tools; if unsure, verify with list_dir. Do not guess or fabricate accessible paths.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Directory path to list without recursion."
    }
  },
  "required": [
    "path"
  ]
}
```

### `search_files`

- Label: Search Files
- Category: `filesystem`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `search grep glob files content regex`

Search authorized files by content regex or file-path glob. Use target=content to search inside files and target=files to find file paths; target=files only uses pattern/path/head_limit/offset/include_hidden. Use list_dir for a single directory level and read when you already know the path.

Guidelines:
- Use search_files to find file paths or content; prefer it over bash with grep/find/ls -R.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "pattern": {
      "type": "string",
      "description": "[both] Search expression. target=content: ripgrep regex over file contents. target=files: file-path glob such as `*.rs` or `src/**/*.rs`."
    },
    "target": {
      "type": "string",
      "enum": [
        "content",
        "files"
      ],
      "description": "[both] `content` searches inside files; `files` searches file paths by glob. Defaults to `content`."
    },
    "path": {
      "type": "string",
      "description": "[both] Optional file or directory to search. Defaults to the workspace; must pass Read permission checks."
    },
    "glob": {
      "type": "string",
      "description": "[content only] Optional file glob filter such as `*.rs` or `**/*.md`. Omit when unused; do not pass an empty string."
    },
    "type": {
      "type": "string",
      "description": "[content only] Optional ripgrep file type filter such as `rust`, `js`, or `py`. Omit when unused."
    },
    "output_mode": {
      "type": "string",
      "enum": [
        "content",
        "files_with_matches",
        "count"
      ],
      "description": "[content only] Return matched lines, files with matches, or per-file counts. Defaults to `files_with_matches`."
    },
    "context": {
      "type": "integer",
      "minimum": 0,
      "description": "[content only] Surrounding context lines when output_mode=content. Defaults to 3 so you can judge a hit without a follow-up read; pass 0 for matched lines only. Ignored otherwise."
    },
    "head_limit": {
      "anyOf": [
        {
          "type": "integer",
          "minimum": 1,
          "maximum": 1024
        },
        {
          "type": "null"
        }
      ],
      "description": "[both] Max returned items after offset. Defaults to 64 for content and 128 for files. null = unlimited; 0 is rejected."
    },
    "offset": {
      "type": "integer",
      "minimum": 0,
      "description": "[both] Skip this many items before head_limit. Use next_offset when truncated=true."
    },
    "case_insensitive": {
      "type": "boolean",
      "description": "[content only] Ignore case, equivalent to ripgrep -i. Defaults to false."
    },
    "include_hidden": {
      "type": "boolean",
      "description": "[both] Include hidden files and directories. Defaults to false; .gitignore is still respected."
    }
  },
  "required": [
    "pattern"
  ]
}
```

### `create_plan`

- Label: Create Plan
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `plan create planning goal draft todos reviewer`

Create a new plan file (default `~/.tomcat/plans/<slug>_<hash>.plan.md`, PLAN mode only). Pass `goal` (short objective), `draft` (plan-body content), and an initial flat `todos` list; the runtime derives `plan_id` from goal (do NOT pass plan_id), preserves the complete `draft` and its heading levels between the generated `## Plan` and `## Todos Board` headings (stripping only legacy wrappers), and writes frontmatter under an advisory lock. A coding plan may include one final todo with kind `acceptance`; the runtime does not append todos. The runtime then asks the user whether to run an independent advisory review, explaining its benefits, additional model usage and potentially several minutes or longer of waiting. Review runs only with explicit consent; skipping leaves the saved plan available immediately. The result is returned in the tool's `review` field. Reviewer output is advisory only and does NOT gate `/plan build`. Calling outside Planning returns a tool error.

Parameters:

```json
{
  "type": "object",
  "description": "Create a plan file (default ~/.tomcat/plans/). Only callable when PlanRuntime mode == Planning. plan_id is derived by runtime from goal; do NOT pass plan_id. For a coding plan, normally include one final `kind=acceptance` todo and describe its acceptance in plain language in the plan body; omitting it does not block creation.",
  "properties": {
    "path": {
      "type": "string",
      "description": "Optional target: a .plan.md file, or a directory ending in /. Defaults to ~/.tomcat/plans/."
    },
    "goal": {
      "type": "string",
      "description": "Concise plan objective (1-3 sentences). Becomes frontmatter `goal` and seeds the derived `plan_id`."
    },
    "draft": {
      "type": "string",
      "description": "Complete Markdown plan body, not a summary: include explanations, diagrams, decisions, tests, and acceptance as needed. Heading levels are preserved, including level-two chapters. Do NOT repeat the generated `## Goal` / `## Plan` / `## Todos Board` headings."
    },
    "todos": {
      "type": "array",
      "description": "Initial flat todo list (>= 1 item). `status` defaults to `pending`.",
      "minItems": 1,
      "items": {
        "type": "object",
        "properties": {
          "id": {
            "type": "string",
            "description": "Stable kebab-case todo id, unique within the plan."
          },
          "content": {
            "type": "string",
            "description": "Single-sentence imperative todo description."
          },
          "status": {
            "type": "string",
            "enum": [
              "pending",
              "in_progress",
              "completed",
              "cancelled"
            ],
            "description": "Initial status. Defaults to `pending`."
          },
          "kind": {
            "type": "string",
            "enum": [
              "work",
              "acceptance"
            ],
            "description": "Optional todo semantic type, default `work`. `acceptance` is only for the final acceptance todo; a plan may have at most one."
          }
        },
        "required": [
          "id",
          "content"
        ]
      }
    }
  },
  "required": [
    "goal",
    "draft",
    "todos"
  ]
}
```

### `mode_switch`

- Label: Switch Mode
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `switch mode chat plan`

Switch the session to Chat or Plan. Call only when the user explicitly asks to switch modes; asking for a plan or for implementation is not such a request. Never starts a plan.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "mode": {
      "type": "string",
      "enum": [
        "chat",
        "plan"
      ],
      "description": "Requested mode."
    }
  },
  "required": [
    "mode"
  ],
  "additionalProperties": false
}
```

### `start_plan`

- Label: Start Plan
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `plan start execute resume build`

Start or resume executing a plan and leave PLAN mode. Call only when the user asks to implement or resume it. In PLAN mode the user is asked to confirm first.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "plan_id": {
      "type": "string",
      "description": "Defaults to the current plan."
    },
    "path": {
      "type": "string",
      "description": "Path of a .plan.md file. If both plan_id and path are given, plan_id wins."
    }
  },
  "additionalProperties": false
}
```

### `update_plan`

- Label: Update Plan
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `plan update todos upsert set_status remove replace`

Apply incremental todo-only ops (`upsert` / `set_status` / `remove`) to the specified or active plan, persisted to its `.plan.md` frontmatter under an advisory lock. Visible in CHAT / PLAN / EXEC. `plan_id` and `path` target the plan; `replace=true` swaps the entire todo list with the provided upsert results. In EXEC, an existing work todo's `content` is frozen; record progress and verification in `set_status.evidence` instead. A plan completes when it has at least one todo and every todo is completed or cancelled. Starting a final `acceptance` todo returns a verify-skill hint; only frontmatter.todos is mutated.

Parameters:

```json
{
  "type": "object",
  "description": "Apply todo ops to the specified or active plan. Callable in CHAT / PLAN / EXEC. `replace=true` swaps the whole todo list with the upsert results; each op is tagged by `kind` (`upsert` / `set_status` / `remove`).",
  "properties": {
    "plan_id": {
      "type": "string",
      "description": "Target plan_id. Omit to use path or the active plan."
    },
    "path": {
      "type": "string",
      "description": "Path of a .plan.md file. If both plan_id and path are given, plan_id wins."
    },
    "replace": {
      "type": "boolean",
      "description": "If true, replace the entire todos[] list with the upsert results in `ops`. Default false."
    },
    "ops": {
      "type": "array",
      "description": "Ordered todo mutations applied atomically.",
      "items": {
        "oneOf": [
          {
            "type": "object",
            "description": "`upsert` creates a todo if id is new, else updates the provided fields.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "upsert",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              },
              "content": {
                "type": "string",
                "description": "Todo content. Required when creating a brand-new todo."
              },
              "status": {
                "type": "string",
                "enum": [
                  "pending",
                  "in_progress",
                  "completed",
                  "cancelled"
                ],
                "description": "For `upsert` (optional) and `set_status` (required). `in_progress` only allowed when plan.state == executing."
              },
              "todo_kind": {
                "type": "string",
                "enum": [
                  "work",
                  "acceptance"
                ],
                "description": "Todo semantic type. Defaults to work. `kind` already identifies the operation, so todo type uses this separate key. `acceptance` is only for the one final acceptance todo in a plan."
              }
            },
            "required": [
              "kind",
              "id"
            ],
            "additionalProperties": false
          },
          {
            "type": "object",
            "description": "`set_status` only changes status for an existing todo.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "set_status",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              },
              "status": {
                "type": "string",
                "enum": [
                  "pending",
                  "in_progress",
                  "completed",
                  "cancelled"
                ],
                "description": "For `upsert` (optional) and `set_status` (required). `in_progress` only allowed when plan.state == executing."
              },
              "evidence": {
                "type": "array",
                "items": {
                  "type": "string"
                },
                "description": "Completion evidence. Only valid with status=`completed`; include concrete verification such as task:<id>, file:<path>, or a command outcome."
              }
            },
            "required": [
              "kind",
              "id",
              "status"
            ],
            "additionalProperties": false
          },
          {
            "type": "object",
            "description": "`remove` deletes a todo by id.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "remove",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              }
            },
            "required": [
              "kind",
              "id"
            ],
            "additionalProperties": false
          }
        ]
      }
    }
  }
}
```

### `todos`

- Label: Todos
- Category: `filesystem`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `todos upsert set_status remove scratchpad new_todos replace`

Manage this Agent session's private working document, not the active PlanFile (use `update_plan` for its todos). Saves before returning items, document identity, title and absolute `todos_path`. Use `read` on that path for the Markdown and evidence.

When tracking work with `todos`, mark each item `in_progress` as you start it. Multiple items may be `in_progress` at once. As soon as you know an item is done, mark it `completed` without waiting for other items or the final reply. Leave unstarted items `pending`, and do not mark an item complete while a result it needs is still pending.

Parameters:

```json
{
  "type": "object",
  "description": "Saved Agent-session Todos (CHAT / PLAN / EXEC).",
  "properties": {
    "new_todos": {
      "type": "boolean",
      "description": "If true, clear the current scratchpad before applying ops (same session file is overwritten). Default false."
    },
    "title": {
      "type": "string",
      "description": "Optional title. Omit to preserve it; an empty string clears it."
    },
    "draft": {
      "type": "string",
      "description": "Complete Markdown body, preserved verbatim. Omit to keep it; an empty string clears it. Can be updated without ops."
    },
    "replace": {
      "type": "boolean",
      "description": "If true, replace the entire todo list with the upsert results in `ops`. Default false."
    },
    "ops": {
      "type": "array",
      "description": "Optional ordered mutations. Supply ops, draft, title or new_todos=true. replace=true requires non-empty upsert-only ops; it preserves the body, title and document identity, but rebuilds items without old evidence.",
      "items": {
        "oneOf": [
          {
            "type": "object",
            "description": "`upsert` creates a todo if id is new, else updates the provided fields.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "upsert",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              },
              "content": {
                "type": "string",
                "description": "Todo content. Required when creating a brand-new todo."
              },
              "status": {
                "type": "string",
                "enum": [
                  "pending",
                  "in_progress",
                  "completed",
                  "cancelled"
                ],
                "description": "For `upsert` (optional) and `set_status` (required)."
              }
            },
            "required": [
              "kind",
              "id"
            ],
            "additionalProperties": false
          },
          {
            "type": "object",
            "description": "`set_status` only changes status for an existing todo.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "set_status",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              },
              "status": {
                "type": "string",
                "enum": [
                  "pending",
                  "in_progress",
                  "completed",
                  "cancelled"
                ],
                "description": "For `upsert` (optional) and `set_status` (required)."
              },
              "evidence": {
                "type": "array",
                "items": {
                  "type": "string"
                },
                "description": "Completion evidence. Only valid with status=`completed`; include concrete verification such as task:<id>, file:<path>, or a command outcome."
              }
            },
            "required": [
              "kind",
              "id",
              "status"
            ],
            "additionalProperties": false
          },
          {
            "type": "object",
            "description": "`remove` deletes a todo by id.",
            "properties": {
              "kind": {
                "type": "string",
                "const": "remove",
                "description": "Operation kind."
              },
              "id": {
                "type": "string",
                "description": "Target todo id (kebab-case)."
              }
            },
            "required": [
              "kind",
              "id"
            ],
            "additionalProperties": false
          }
        ]
      }
    }
  }
}
```

### `ask_question`

- Label: Ask Question
- Category: `filesystem`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `plan ask question single choice recommended custom skip`

Ask the user 1-4 structured single-choice questions. Each question has 2-4 `options` (stable `id` + `label`); exactly one option must carry `recommended: true` (UI renders it with an `— 推荐` suffix). The UI auto-appends a `__custom__` free-text slot (do NOT declare it) and a per-question `skip`. The tool blocks until the user answers, skips, or cancels (cancel -> `{ cancelled: true }`, not a ToolError). Visible in CHAT / PLAN / EXEC / Pending / Completed. During plan execution, ask only when necessary.

Parameters:

```json
{
  "type": "object",
  "description": "Block-await structured single-choice answers from the user. Each question has 2-4 options with stable ids; exactly one option must carry `recommended: true`. The UI auto-appends a `__custom__` slot and a `skip` action — do not declare `__custom__` yourself.",
  "properties": {
    "questions": {
      "type": "array",
      "description": "1-4 questions presented in one panel turn.",
      "minItems": 1,
      "maxItems": 4,
      "items": {
        "type": "object",
        "properties": {
          "id": {
            "type": "string",
            "description": "Stable question id (kebab-case), unique within the panel turn."
          },
          "prompt": {
            "type": "string",
            "description": "Question text shown to the user (max 500 chars)."
          },
          "options": {
            "type": "array",
            "description": "2-4 options. Exactly one option must carry `recommended: true`.",
            "minItems": 2,
            "maxItems": 4,
            "items": {
              "type": "object",
              "properties": {
                "id": {
                  "type": "string",
                  "description": "Stable option id (kebab-case), unique within this question. Reserved id `__custom__` is forbidden — the UI appends it automatically."
                },
                "label": {
                  "type": "string",
                  "description": "Human-readable option label (max 200 chars)."
                },
                "recommended": {
                  "type": "boolean",
                  "description": "Mark exactly one option per question as recommended; the UI suffixes it with `— 推荐`."
                }
              },
              "required": [
                "id",
                "label"
              ]
            }
          }
        },
        "required": [
          "id",
          "prompt",
          "options"
        ]
      }
    }
  },
  "required": [
    "questions"
  ]
}
```

## Exec

### `bash`

- Label: Bash
- Category: `exec`
- Permission scope: `Bash`
- Read only: `false`
- Destructive: `true`
- Search hint: `bash shell command test build git background`

Run a shell command through the permission gate (builds, tests, git inspection, other CLI workflows). Avoid destructive commands unless the user explicitly asked and the permission prompt allows it. Prefer tool-native file APIs over bash for reading or editing files; bash path access is still checked and audited.

Set `run_in_background: true` for long-running commands (builds, watchers, dev servers): the call returns immediately with `task_id` + `log_path`, driven via `task_output` / `task_stop` / `task_list`. A trailing `&` still runs inside the same foreground call, so prefer `run_in_background: true` to outlive the current tool round.

Guidelines:
- Prefer tool-native file APIs over bash for reading or editing files.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "command": {
      "type": "string",
      "description": "Complete shell command line, including the executable and every argument. Supports pipes, &&, ||, ;, redirects, globbing, and quotes. Always runs via `sh -c` (Unix) / Git Bash `bash -c` (Windows; write Windows paths with forward slashes, e.g. C:/Users/...)."
    },
    "cwd": {
      "type": "string",
      "description": "Optional working directory. Empty or omitted uses the session working directory; relative paths are resolved from it. Use an absolute path or `~/...` to override; shell vars like `$HOME` are NOT expanded here."
    },
    "foreground_wait_ms": {
      "type": "integer",
      "description": "How long this call waits in the foreground. Values clamp to 8000-16000ms; expiry keeps the same tracked process running. Ignored when run_in_background=true."
    },
    "run_in_background": {
      "type": "boolean",
      "description": "When true, spawn as a background task and return { task_id, log_path } immediately; pair with task_output/task_stop/task_list. Defaults to false."
    }
  },
  "required": [
    "command"
  ]
}
```

### `task_output`

- Label: Bash Task Output
- Category: `exec`
- Permission scope: `Bash`
- Read only: `true`
- Destructive: `false`
- Search hint: `bash background task output tail log`

Read incremental output from a background `bash` task (started with run_in_background=true). Returns a UTF-8 lossy chunk from `since` plus `finished` and `exit_code`; pass the previous response's `next_offset` as the next `since` to tail across turns (first call may omit `since`). `block=false` (default) returns immediately; `block=true` waits for completion, a queued message or `wait_ms` expiry (default 5000; block=true clamps to 5000-600000ms; block=false ignores wait_ms). While a task runs, prefer doing independent work. Block only when your remaining work depends on its result: use `block=true` with a `wait_ms` matching the expected runtime (builds/tests: 300000-600000) instead of repeating short waits. Mid-stream output does not interrupt the wait. Blocking waits add a `wakeReason` of `finished` | `message_arrived` | `wait_window_elapsed`; a `wait_window_elapsed` wakeReason is NOT a failure, so inspect `content` first (`content=""` means no new output arrived during that slice) and wait again only if you still need to. Do not busy-poll. See the background bash tasks section in the system prompt for the full workflow.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "task_id": {
      "type": "string",
      "description": "The task_id returned by a previous `bash` call with run_in_background=true."
    },
    "since": {
      "type": "integer",
      "minimum": 0,
      "description": "Byte offset to start from; pass the previous response's `next_offset` to tail. Defaults to 0."
    },
    "block": {
      "type": "boolean",
      "description": "If true, wait for `finished`, `message_arrived`, or `wait_window_elapsed` and return it as wakeReason. Mid-stream output does not interrupt the wait. Default false."
    },
    "wait_ms": {
      "type": "integer",
      "minimum": 0,
      "maximum": 600000,
      "description": "Observation window for block=true (default 5000, clamped to 5000-600000ms). Ignored when block=false. It never stops the task."
    }
  },
  "required": [
    "task_id"
  ]
}
```

### `task_stop`

- Label: Bash Task Stop
- Category: `exec`
- Permission scope: `Bash`
- Read only: `false`
- Destructive: `true`
- Search hint: `bash background task stop kill cancel`

Stop a background `bash` task by its `task_id` (SIGKILL to the whole process group on Unix). Subsequent `task_output` calls return `finished=true` with `exit_code=-1`.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "task_id": {
      "type": "string",
      "description": "The task_id returned by a previous `bash` call with run_in_background=true."
    }
  },
  "required": [
    "task_id"
  ]
}
```

### `task_list`

- Label: Bash Task List
- Category: `exec`
- Permission scope: `Bash`
- Read only: `true`
- Destructive: `false`
- Search hint: `bash background task list status enumerate`

Return {tasks, omittedFinished}: all active shell tasks and the 10 most recently ended, with status, command (up to 200 characters for ended tasks), start time and log path.

Parameters:

```json
{
  "type": "object",
  "properties": {},
  "required": []
}
```

### `web_search`

- Label: Web Search
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `web search internet query`

Search the web and return normalized search hits. Use this to discover candidate URLs/snippets; use `web_fetch` when you need one URL body afterward. Required `query`, plus optional `count`, `freshness`, `country`, `language`, and `domain_filter`. Tomcat tries enabled search backends in settings order and returns normalized hits from the first successful backend. Preserve source attribution when citing, and mind the current date for time-sensitive queries.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "query": {
      "type": "string",
      "description": "Search query text (required); prefer natural-language keywords."
    },
    "count": {
      "type": "integer",
      "minimum": 1,
      "maximum": 20,
      "description": "Number of hits to request. Defaults to 5, capped at 20."
    },
    "freshness": {
      "type": [
        "string",
        "null"
      ],
      "enum": [
        "day",
        "week",
        "month",
        "year",
        null
      ],
      "description": "Optional recency filter (`day`/`week`/`month`/`year`); omit or null for none."
    },
    "country": {
      "type": [
        "string",
        "null"
      ],
      "description": "Optional ISO 3166-1 alpha-2 country hint such as `us` or `cn`."
    },
    "language": {
      "type": [
        "string",
        "null"
      ],
      "description": "Optional ISO 639-1 language hint such as `en` or `zh`."
    },
    "domain_filter": {
      "type": "array",
      "description": "Optional allowlist of bare-host domains such as `github.com`.",
      "items": {
        "type": "string",
        "description": "One allowed domain suffix."
      }
    }
  },
  "required": [
    "query"
  ]
}
```

### `web_fetch`

- Label: Web Fetch
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `web fetch url markdown html pdf redirect`

Fetch one specific URL and return cleaned page content. Use this after `web_search` when you already have a candidate URL. Unsafe hosts (embedded credentials, single-label / IP-literal, private/loopback) are rejected; off-host redirects are not auto-followed and instead return structured redirect info so you can decide whether to refetch. Small text/html returns inline; large text and binary payloads (PDF/images) are persisted with a head preview plus `persisted_output_path`. Required `url`, plus optional `prompt` (warning-only) and `format` (`markdown` or `text`).

Parameters:

```json
{
  "type": "object",
  "properties": {
    "url": {
      "type": "string",
      "description": "Target URL (required). Must be an http(s) URL without embedded credentials or private/IP-literal hosts."
    },
    "prompt": {
      "type": [
        "string",
        "null"
      ],
      "description": "Optional extraction intent (MVP: recorded as a warning only, does not change fetched content)."
    },
    "format": {
      "type": "string",
      "enum": [
        "markdown",
        "text"
      ],
      "description": "Output format for textual pages. Defaults to `markdown`; use `text` for plain text."
    }
  },
  "required": [
    "url"
  ]
}
```

### `tool_search`

- Label: Tool Search
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `deferred connector MCP CLI A2A plugin tool search discover`

Discover deferred tools from connected connectors (MCP now; CLI/A2A/plugins later) that are intentionally kept OUT of your tool set to keep the prompt small and cache-stable. When load_skill is available, before first use in a session you MUST load the "connectors" skill via load_skill("connectors") — it teaches the full search -> describe -> call workflow and when to batch calls via code. Modes: tool_search() lists sources (name, type, description, tool_count); tool_search(source="…") lists that source's tool names + short descriptions (no schema); tool_search(query="…") keyword-searches across sources (add source= to scope). Then use tool_describe([names]) to fetch schemas and tool_call(name, arguments) to invoke. Output returns in the conversation, never in the prompt prefix.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "query": {
      "type": [
        "string",
        "null"
      ],
      "description": "Optional keywords for cross-source search. Omit together with source to list sources."
    },
    "source": {
      "type": [
        "string",
        "null"
      ],
      "description": "Optional connector source name. Without query, lists this source's tool cards; with query, scopes search."
    },
    "limit": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 1,
      "maximum": 100,
      "description": "Maximum returned entries. Defaults to 20."
    },
    "offset": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0,
      "description": "Number of entries to skip. Defaults to 0."
    }
  },
  "required": []
}
```

### `tool_describe`

- Label: Tool Describe
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `deferred connector MCP tool schema describe batch`

Fetch full input schemas for one or more deferred tools found via tool_search. Pass names (array; a single tool is ["name"]). Returns each tool's inputSchema + description in input order; unknown names are reported in errors without failing the rest. Batch related tools in one call to avoid repeated round trips, then tool_call to invoke.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "names": {
      "type": "array",
      "minItems": 1,
      "description": "One or more canonical names returned by tool_search. Batch related tools to fetch schemas together.",
      "items": {
        "type": "string",
        "minLength": 1
      }
    }
  },
  "required": [
    "names"
  ]
}
```

### `tool_call`

- Label: Tool Call
- Category: `exec`
- Permission scope: `Bash`
- Read only: `false`
- Destructive: `false`
- Search hint: `deferred connector MCP CLI A2A plugin tool invoke call`

Invoke one deferred tool found via tool_search/tool_describe. Pass name (e.g. mcp__<source>__<tool>) and arguments matching its inputSchema. Runs through the same trust/permission gate as native connector tools; image results stream back to you. To call one tool many times (fan-out) or filter large results, prefer writing code (see the connectors skill) over many tool_call rounds.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "description": "Canonical deferred tool name returned by tool_search."
    },
    "arguments": {
      "type": "object",
      "description": "Arguments matching the inputSchema returned by tool_describe."
    }
  },
  "required": [
    "name",
    "arguments"
  ]
}
```

### `tool_run_code`

- Label: Tool Run Code
- Category: `exec`
- Permission scope: `Bash`
- Read only: `false`
- Destructive: `false`
- Search hint: `deferred connector MCP JavaScript code fan-out aggregate filter`

Run short JavaScript to call deferred connector tools repeatedly and return one compact final value. Before use, load the connectors skill for the allowed callTool(name, arguments) API and examples. Use this only for fan-out, filtering a large result, or aggregation; use tool_call for a short sequential workflow. The code runs in the existing plugin QuickJS VM with the configured heap, timeout, and interrupt limits. It has no host filesystem, shell, network, or arbitrary host API: callTool is its only host capability and uses the same connector trust path as tool_call. Return a JSON-compatible value. MCP image blocks are extracted for vision before final text is truncated.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "code": {
      "type": "string",
      "minLength": 1,
      "description": "JavaScript function body. Use await callTool(name, arguments) and return one JSON-compatible final value."
    }
  },
  "required": [
    "code"
  ]
}
```

### `dispatch_agent`

- Label: Dispatch Agent
- Category: `exec`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`
- Search hint: `dispatch agent explorer subagent investigate parallel findings`

Investigations: use read-only Explorer or search. For multiple unknown subsystems, independent questions, large raw reads: Batch known questions in `tasks` (self-contained prompt; `run_in_background` optional). Workers: explicit Worker requests only; first call load_skill("dispatch-workers") alone.

Guidelines:
- Prefer direct `search_files` / `read` for simple tasks, project rules (AGENTS/README), known files or symbols, confirming one implementation, or questions answerable in one or two batches. Do not use Explorer for self-review, a final audit of your own Plan, or work already covered by the Plan/Code Reviewer. Fill gaps directly after reports; redispatch only for a new blocker direct tools cannot resolve.
- Use background Explorer only if you can work independently of its findings. Reports contain conclusions and `path:line` references, not raw files or new user authorization. Reports arrive automatically; don't poll. End the turn if there's nothing else to do.


Parameters:

```json
{
  "type": "object",
  "properties": {
    "tasks": {
      "type": "array",
      "minItems": 1,
      "items": {
        "type": "object",
        "properties": {
          "type": {
            "type": "string",
            "enum": [
              "explorer",
              "worker"
            ],
            "description": "Investigate or implement."
          },
          "description": {
            "type": "string",
            "minLength": 1,
            "maxLength": 120,
            "description": "Short, single-line task title for the user."
          },
          "prompt": {
            "type": "string",
            "description": "State the goal, scope and expected result; the child cannot see this chat."
          },
          "standalone": {
            "type": "boolean",
            "description": "Worker only: true for work outside the executing plan."
          },
          "repo": {
            "type": [
              "string",
              "null"
            ],
            "description": "Worker repo; default parent cwd."
          }
        },
        "required": [
          "type",
          "description",
          "prompt"
        ]
      },
      "description": "One role per batch; at most 8 Explorers."
    },
    "run_in_background": {
      "type": "boolean",
      "description": "Return tickets instead of reports. Default false."
    }
  },
  "required": [
    "tasks"
  ]
}
```

### `resume_agent`

- Label: Resume Worker
- Category: `exec`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `false`

Continue a Worker: queue instructions if running, restore history if finished. New work: dispatch_agent.

Parameters:

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "prompt"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "description": "ID from ticket, report or subagent_list."
    },
    "prompt": {
      "type": "string",
      "minLength": 1,
      "description": "Follow-up instructions."
    }
  }
}
```

### `subagent_list`

- Label: List Subagents
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`

List this session's children and their current state.

Parameters:

```json
{
  "type": "object",
  "properties": {},
  "required": []
}
```

### `subagent_output`

- Label: Subagent Output
- Category: `exec`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`

Get one child's report by ID, even after compaction. A running child returns its activity immediately.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "description": "Child ID from this session's ticket or subagent_list."
    }
  },
  "required": [
    "id"
  ]
}
```

### `subagent_stop`

- Label: Stop Subagent
- Category: `exec`
- Permission scope: `Read`
- Read only: `false`
- Destructive: `false`

Request cancellation of one child by ID. Parent and siblings continue; stopping is not stopped.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "description": "Child ID from this session's ticket or subagent_list."
    }
  },
  "required": [
    "id"
  ]
}
```

## Config

### `config_get`

- Label: Config Get
- Category: `config`
- Permission scope: `Read`
- Read only: `true`
- Destructive: `false`
- Search hint: `config get workspace primitive model`

Read one documented Tomcat configuration key (e.g. llm.title_model or plan.lock_timeout_ms). Addresses are redacted. Credentials, unknown keys and whole sections except workspace are denied. Missing values return not_set.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "key": {
      "type": "string",
      "description": "Configuration dot-path, e.g. workspace.workspace_roots, primitive.path_rules, or agent.id."
    }
  },
  "required": [
    "key"
  ]
}
```

### `config_set`

- Label: Config Set
- Category: `config`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `true`
- Search hint: `config set workspace roots path rules model`

Change one allowed Tomcat setting after preview and confirmation. Lists are append-only: supply one JSON element (e.g. workspace.workspace_roots, tools.web_search.backends); never delete or replace a list. Set scalars such as llm.title_model (catalog ID), context.compaction_thinking_level or log.level. Never supply secrets. llm.default_model, security.*, storage.*, agent.id and primitive.auto_confirm are read-only.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "key": {
      "type": "string",
      "description": "Allowed configuration dot-path to update."
    },
    "value": {
      "type": "string",
      "description": "Scalar replacement value, or one JSON element string for append-only array fields such as workspace roots and path rules."
    }
  },
  "required": [
    "key",
    "value"
  ]
}
```

### `package_install`

- Label: Package Install
- Category: `config`
- Permission scope: `Write`
- Read only: `false`
- Destructive: `true`
- Search hint: `package install skill plugin source scope global agent`

Install a local Tomcat package, skill, or plugin after confirmation. Pass a local source path and scope (`scope`, `agent`, or `global`); `scope` requires the session's explicit project root. The operation validates the package before writing and returns a machine-readable `status` (`installed`, `cancelled`, `denied`, or `failed`) plus installed resources and `inventory_dirty` for the next session refresh.

Parameters:

```json
{
  "type": "object",
  "properties": {
    "source": {
      "type": "string",
      "description": "Absolute local directory or package.json/plugin.json/SKILL.md to install."
    },
    "scope": {
      "type": "string",
      "enum": [
        "scope",
        "agent",
        "global"
      ],
      "description": "Installation scope. Defaults to scope. Scope requires this session to have an explicit project root."
    }
  },
  "required": [
    "source"
  ],
  "additionalProperties": false
}
```

