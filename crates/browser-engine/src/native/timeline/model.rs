use std::collections::HashMap;

use serde_json::{Value, json};

pub(super) fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn short_path<'a>(path: &'a str, cwd: &str) -> &'a str {
    path.strip_prefix(cwd)
        .and_then(|p| p.strip_prefix('/'))
        .filter(|_| !cwd.is_empty())
        .unwrap_or(path)
}

fn json_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

fn input(content: &[Value]) -> (String, Vec<Value>) {
    let mut parts = Vec::new();
    let mut attachments = Vec::new();
    for entry in content {
        match string(&entry["type"]) {
            "text" => {
                let mut lines: Vec<&str> = string(&entry["text"]).split('\n').collect();
                let index = attachments.len();
                while let Some(encoded) = lines
                    .last()
                    .and_then(|s| s.strip_prefix("Referenced path: "))
                {
                    let path: String = serde_json::from_str(encoded).unwrap_or_default();
                    if !path.starts_with('/') {
                        break;
                    }
                    attachments.insert(index, json!({"type":"file", "path":path}));
                    lines.pop();
                }
                parts.push(lines.join("\n"));
            }
            kind @ ("skill" | "mention") => {
                let token = format!(
                    "{}{}",
                    if kind == "skill" { "$" } else { "@" },
                    string(&entry["name"])
                );
                if !parts.join(" ").contains(&token) {
                    parts.push(token);
                }
            }
            _ => attachments.push(entry.clone()),
        }
    }
    (parts.join("\n"), attachments)
}

fn status_title(status: &str) -> &str {
    match status {
        "inProgress" => "In progress",
        "completed" => "Completed",
        "failed" => "Failed",
        "declined" => "Declined",
        "interrupted" => "Interrupted",
        _ => status,
    }
}

fn title(item: &Value, cwd: &str) -> String {
    let kind = string(&item["type"]);
    let live = string(&item["status"]) == "inProgress";
    match kind {
        "commandExecution" => {
            let mut command = string(&item["command"]);
            for prefix in [
                "/bin/zsh -lc '",
                "/bin/bash -lc '",
                "/bin/sh -c '",
                "zsh -lc '",
                "bash -lc '",
            ] {
                if let Some(inner) = command
                    .strip_prefix(prefix)
                    .and_then(|v| v.strip_suffix('\''))
                {
                    command = inner;
                    break;
                }
            }
            format!("{}{}", if live { "Running " } else { "Ran " }, command)
        }
        "mcpToolCall" | "dynamicToolCall" => {
            let explicit = string(&item["title"]);
            let explicit = if explicit.is_empty() {
                string(&item["arguments"]["title"])
            } else {
                explicit
            };
            if !explicit.is_empty() {
                return explicit.into();
            }
            let server = string(&item["server"]);
            let tool = string(&item["tool"]);
            let tool = if tool.is_empty() { "Tool" } else { tool };
            if server.is_empty() {
                tool.into()
            } else {
                format!("{server} · {tool}")
            }
        }
        "webSearch" => format!(
            "{}{}",
            if live {
                "Searching the web for "
            } else {
                "Searched the web for "
            },
            string(&item["query"])
        ),
        "imageView" => format!("View  {}", short_path(string(&item["path"]), cwd)),
        "imageGeneration" => "Generate image".into(),
        "sleep" => "Wait".into(),
        "reasoning" => array(&item["summary"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .replace("**", ""),
        "plan" => "Plan".into(),
        "contextCompaction" => "Compact conversation".into(),
        "enteredReviewMode" | "exitedReviewMode" => "Review".into(),
        "" => "Activity".into(),
        _ => kind.into(),
    }
}

fn body(item: &Value) -> String {
    match string(&item["type"]) {
        "commandExecution" => {
            let mut parts = Vec::new();
            if !string(&item["command"]).is_empty() {
                parts.push(format!("$ {}", string(&item["command"])));
            }
            if !string(&item["aggregatedOutput"]).is_empty() {
                parts.push(format!("Output\n{}", string(&item["aggregatedOutput"])));
            }
            parts.join("\n")
        }
        "reasoning" => array(&item["summary"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        "functionCallOutput" => json_text(&item["output"]),
        "mcpToolCall" | "dynamicToolCall" => {
            ["arguments", "progress", "result", "contentItems", "error"]
                .iter()
                .filter_map(|key| {
                    let value = json_text(&item[*key]);
                    if value.is_empty() {
                        None
                    } else {
                        let label = format!("{}{}", key[..1].to_uppercase(), &key[1..]);
                        Some(format!("{label}\n{value}"))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        }
        _ => string(&item["text"]).into(),
    }
}

struct Builder<'a> {
    rows: Vec<Value>,
    expanded: &'a HashMap<String, bool>,
    scale: f64,
    cwd: &'a str,
}

impl Builder<'_> {
    fn open(&self, key: &str, fallback: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(fallback)
    }

    fn add(&mut self, id: &str, kind: &str, title: &str, body: &str, expanded: bool, extra: Value) {
        let mut row = json!({"id":id, "kind":kind, "title":title, "body":body, "expanded":expanded, "scale":self.scale});
        if let (Some(row), Value::Object(extra)) = (row.as_object_mut(), extra) {
            row.extend(extra);
        }
        self.rows.push(row);
    }

    fn related(&mut self, items: &[(String, Value)], active: bool) {
        if items.is_empty() {
            return;
        }
        let first = &items[0].1;
        let summary = string(&first["type"]) == "reasoning";
        let nested = items.len() > 1;
        if nested {
            let key = format!("group:{}", items[0].0);
            let open = self.open(&key, active);
            let mut heading = title(first, self.cwd);
            if !summary && string(&first["type"]) == "commandExecution" {
                let live = items
                    .iter()
                    .any(|(_, i)| string(&i["status"]) == "inProgress");
                heading = format!(
                    "{} {} commands",
                    if live { "Running" } else { "Ran" },
                    items.len()
                );
            } else if !summary {
                heading = format!("{heading} · {} actions", items.len());
            }
            let head = heading.lines().next().unwrap_or_default().to_owned();
            let more = if open && summary && (heading.chars().count() > 60 || heading != head) {
                heading.as_str()
            } else {
                ""
            };
            self.add(
                &key,
                "fold",
                &head,
                more,
                open,
                json!({"symbol":"display", "fullTitle":heading, "prose":true}),
            );
            if !open {
                return;
            }
        }
        for (index, (id, item)) in items.iter().enumerate() {
            if nested && summary && index == 0 {
                continue;
            }
            let kind = string(&item["type"]);
            let key = format!("action:{id}");
            let mut detail = body(item);
            let mut heading = title(item, self.cwd);
            let mut prose = matches!(kind, "reasoning" | "plan");
            let status = status_title(string(&item["status"]));
            let mut detail_head = Vec::new();
            if !status.is_empty() {
                detail_head.push(format!("Status: {status}"));
            }
            if item["exitCode"].is_number() {
                detail_head.push(format!("Exit code: {}", item["exitCode"]));
            }
            let detail_head = detail_head.join(" · ");
            if detail.is_empty() && (heading.chars().count() > 60 || heading.contains('\n')) {
                detail.clone_from(&heading);
                prose = true;
            }
            let has_detail = !detail.is_empty() || !detail_head.is_empty();
            let open = has_detail && self.open(&key, false);
            if matches!(string(&item["status"]), "failed" | "declined") {
                heading = format!("{heading} · {status}");
            }
            let symbol = match kind {
                "commandExecution" => "terminal",
                "webSearch" => "magnifyingglass",
                "imageView" | "imageGeneration" => "photo",
                "plan" => "checklist",
                _ => "display",
            };
            self.add(
                &key,
                "action",
                heading.lines().next().unwrap_or_default(),
                if open { &detail } else { "" },
                open,
                json!({"symbol":symbol, "nested":nested, "leaf":!has_detail, "fullTitle":heading,
                    "prose":prose, "detailHeading":if open { detail_head } else { String::new() }}),
            );
        }
    }

    fn group(&mut self, group: &mut Vec<(String, Value)>, active: bool) {
        let mut start = 0;
        while start < group.len() {
            let kind = string(&group[start].1["type"]);
            let summary = kind == "reasoning";
            let mut end = start + 1;
            while end < group.len() {
                let next = string(&group[end].1["type"]);
                if next == "reasoning" || (!summary && next != kind) {
                    break;
                }
                end += 1;
            }
            self.related(&group[start..end], active);
            start = end;
        }
        group.clear();
    }

    fn diff(&mut self, patch: &str, path: &str, key: &str) {
        let id = format!("diff:{key}");
        let open = self.open(&id, false);
        let plus = patch
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .count();
        let minus = patch
            .lines()
            .filter(|l| l.starts_with('-') && !l.starts_with("---"))
            .count();
        let title = format!(
            "{}   +{plus} −{minus}",
            if path.is_empty() { "Changes" } else { path }
        );
        self.add(
            &id,
            "diff",
            &title,
            if open { patch } else { "" },
            open,
            Value::Null,
        );
    }

    fn agent(&mut self, item: &Value, key: &str) {
        let single = string(&item["agentThreadId"]);
        let ids = if single.is_empty() {
            array(&item["receiverThreadIds"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
        } else {
            vec![single]
        };
        let mut agents = Vec::new();
        let mut parts = Vec::new();
        if !string(&item["prompt"]).is_empty() {
            parts.push(string(&item["prompt"]).to_owned());
        }
        for id in ids.into_iter().filter(|s| !s.is_empty()) {
            let state = &item["agentsStates"][id];
            agents.push(json!({"id":id, "status":string(&state["status"])}));
            if !string(&state["message"]).is_empty() {
                parts.push(string(&state["message"]).into());
            }
        }
        if !single.is_empty() && !string(&item["kind"]).is_empty() {
            parts.push(format!(
                "{} · {}",
                string(&item["kind"]),
                string(&item["agentPath"])
            ));
        }
        let title = if agents.len() > 1 {
            format!("Subagent activity · {} agents", agents.len())
        } else if agents.len() == 1 && !string(&agents[0]["status"]).is_empty() {
            format!("Subagent activity · {}", string(&agents[0]["status"]))
        } else {
            "Subagent activity".into()
        };
        let id = format!("agent:{key}");
        let open = self.open(&id, false);
        let detail = parts.join("\n\n");
        self.add(
            &id,
            "agent",
            &title,
            if open { &detail } else { "" },
            open,
            json!({"agents":if open { agents } else { Vec::new() }, "prose":true}),
        );
    }
}

pub(super) fn rows(model: &Value, expanded: &HashMap<String, bool>) -> Vec<Value> {
    let scale = model["fontScale"].as_f64().unwrap_or(1.0).clamp(0.75, 2.0);
    let cwd = string(&model["cwd"]);
    let mut b = Builder {
        rows: Vec::new(),
        expanded,
        scale,
        cwd,
    };
    let turns = array(&model["turns"]);
    for (turn_index, turn) in turns.iter().enumerate() {
        if !turn.is_object() {
            continue;
        }
        let turn_id = if string(&turn["id"]).is_empty() {
            format!("turn-{turn_index}")
        } else {
            string(&turn["id"]).into()
        };
        let items = array(&turn["items"]);
        let active = string(&turn["status"]) == "inProgress";
        let answer = items.iter().rposition(|i| {
            string(&i["type"]) == "agentMessage" && string(&i["phase"]) != "commentary"
        });
        let mut fold = !active
            && answer.is_some_and(|n| {
                items[..n].iter().any(|i| {
                    let kind = string(&i["type"]);
                    i.is_object()
                        && kind != "userMessage"
                        && (kind != "reasoning" || !title(i, cwd).is_empty())
                })
            });
        let mut showing = true;
        let mut added = false;
        let mut group = Vec::new();
        let mut has_diff = false;
        let mut index = 0;
        for (position, raw) in items.iter().enumerate() {
            if !raw.is_object() {
                continue;
            }
            let item_id = if string(&raw["id"]).is_empty() {
                format!("item-{index}")
            } else {
                string(&raw["id"]).into()
            };
            index += 1;
            let key = format!("{turn_id}/{item_id}");
            let kind = string(&raw["type"]);
            if kind == "reasoning" && title(raw, cwd).is_empty() {
                continue;
            }
            if kind == "imageGeneration" {
                let result = string(&raw["result"]);
                let path = string(&raw["savedPath"]);
                if !path.is_empty() || !result.is_empty() {
                    let uri = if result.starts_with("data:") || result.is_empty() {
                        result.into()
                    } else {
                        format!("data:image/png;base64,{result}")
                    };
                    b.add(
                        &key,
                        "generated",
                        "",
                        "",
                        false,
                        json!({"attachments":[{"type":"image","path":path,"url":uri}]}),
                    );
                    continue;
                }
            }
            if fold
                && Some(position) != answer
                && !matches!(
                    kind,
                    "userMessage" | "fileChange" | "collabAgentToolCall" | "subAgentActivity"
                )
            {
                if !added {
                    let id = format!("work:{turn_id}");
                    showing = b.open(&id, false);
                    let seconds = turn["durationMs"].as_i64().unwrap_or_default() / 1000;
                    let heading = if seconds >= 60 {
                        format!("Worked for {}m {}s", seconds / 60, seconds % 60)
                    } else if seconds > 0 {
                        format!("Worked for {seconds}s")
                    } else {
                        "View work".into()
                    };
                    b.add(&id, "fold", &heading, "", showing, Value::Null);
                    added = true;
                }
                if !showing {
                    continue;
                }
            }
            if Some(position) == answer {
                fold = false;
            }
            if matches!(
                kind,
                "userMessage"
                    | "agentMessage"
                    | "fileChange"
                    | "collabAgentToolCall"
                    | "subAgentActivity"
            ) {
                b.group(&mut group, false);
                match kind {
                    "userMessage" | "agentMessage" => {
                        let user = kind == "userMessage";
                        let (body, attachments) = if user {
                            input(array(&raw["content"]))
                        } else {
                            (string(&raw["text"]).into(), Vec::new())
                        };
                        let time_key = if user { "startedAtMs" } else { "completedAtMs" };
                        let fallback = if user { "startedAt" } else { "completedAt" };
                        let seconds = raw[time_key]
                            .as_f64()
                            .map(|t| t / 1000.0)
                            .or_else(|| turn[fallback].as_f64())
                            .unwrap_or_default();
                        let final_answer = Some(position) == answer && !active;
                        if !body.is_empty() || !attachments.is_empty() {
                            b.add(&format!("message:{key}"), if user { "user" } else { "message" }, "", &body, false,
                                json!({"attachments":attachments, "time":seconds, "final":final_answer,
                                    "lastAnswer":final_answer && turn_index + 1 == turns.len(), "turnId":turn_id,
                                    "hooks":turn["hookStats"], "branchable":string(&turn["status"]) == "completed" && !model["running"].as_bool().unwrap_or_default()}));
                        }
                    }
                    "fileChange" => {
                        for (i, change) in array(&raw["changes"]).iter().enumerate() {
                            let patch = string(&change["diff"]);
                            if !patch.is_empty() {
                                has_diff = true;
                                b.diff(
                                    patch,
                                    short_path(string(&change["path"]), cwd),
                                    &format!("{key}/{i}"),
                                );
                            }
                        }
                    }
                    _ => b.agent(raw, &key),
                }
            } else {
                group.push((key, raw.clone()));
            }
        }
        b.group(&mut group, active);
        let plan = array(&turn["plan"]);
        if !plan.is_empty() {
            let mut steps = Vec::new();
            if !string(&turn["planExplanation"]).is_empty() {
                steps.push(string(&turn["planExplanation"]).into());
            }
            for entry in plan {
                let mark = match string(&entry["status"]) {
                    "completed" => "✓",
                    "inProgress" => "◉",
                    _ => "○",
                };
                steps.push(format!("{mark}  {}", string(&entry["step"])));
            }
            let id = format!("plan:{turn_id}");
            let open = b.open(&id, active);
            let detail = steps.join("\n");
            b.add(
                &id,
                "action",
                "Plan",
                if open { &detail } else { "" },
                open,
                json!({"prose":true}),
            );
        }
        let patch = string(&turn["diff"]);
        if !patch.is_empty() && !has_diff {
            b.diff(patch, "Turn changes", &turn_id);
        }
        let error = string(&turn["error"]["message"]);
        if !error.is_empty() {
            b.add(
                &format!("error:{turn_id}"),
                "message",
                "",
                &format!("**Error**\n\n{error}"),
                false,
                Value::Null,
            );
        } else if string(&turn["status"]) == "interrupted" {
            b.add(
                &format!("interrupted:{turn_id}"),
                "message",
                "",
                "*Turn interrupted.*",
                false,
                Value::Null,
            );
        }
    }
    let status = if !array(&model["requests"]).is_empty() {
        Some(("blocked", "Waiting for your response"))
    } else if model["running"].as_bool().unwrap_or_default() {
        Some((
            "working",
            if string(&model["state"]) == "Stopping" {
                "Stopping"
            } else if b.rows.last().is_none_or(|r| string(&r["kind"]) == "user") {
                "Thinking"
            } else {
                "Working"
            },
        ))
    } else if !array(&model["queue"]).is_empty() {
        Some((
            "queued",
            if model["paused"].as_bool().unwrap_or_default() {
                "Queue paused"
            } else {
                "Message queued"
            },
        ))
    } else if turns
        .last()
        .is_some_and(|t| string(&t["status"]) == "failed")
    {
        Some(("failed", "Turn failed"))
    } else {
        None
    };
    if let Some((state, title)) = status {
        b.add(
            "status",
            "pending",
            title,
            "",
            false,
            json!({"state":state}),
        );
    }
    let preview = &model["preview"];
    if preview.as_object().is_some_and(|p| !p.is_empty()) {
        let mut body = string(&preview["text"]).to_owned();
        for path in array(&preview["attachments"])
            .iter()
            .filter_map(Value::as_str)
        {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(path.rsplit('/').next().unwrap_or(path));
        }
        let pos = b.rows.len()
            - usize::from(
                b.rows
                    .last()
                    .is_some_and(|r| string(&r["kind"]) == "pending"),
            );
        b.rows.insert(pos, json!({"id":"sending","kind":"user","body":body,"scale":scale,"attachments":[],"time":0,"expanded":false}));
    }
    b.rows
}
