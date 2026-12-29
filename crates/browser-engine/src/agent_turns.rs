use std::collections::{BTreeSet, HashSet};

use serde_json::{Value, json};

/// A thread's v2 turns, including the latest turn-level diff and plan.
#[derive(Default)]
pub(crate) struct Turns {
    turns: Vec<Value>,
    completed_items: HashSet<(String, String)>,
    synthetic_items: HashSet<(String, String)>,
    started_turns: HashSet<String>,
    changed: BTreeSet<usize>,
    reset_delivery: bool,
}

impl Turns {
    pub(crate) fn load(&mut self, turns: Vec<Value>) {
        self.turns.clear();
        self.changed.clear();
        self.reset_delivery = true;
        self.completed_items.clear();
        self.synthetic_items.clear();
        self.started_turns.clear();
        for turn in turns {
            let Some(id) = string(&turn, "id").map(str::to_owned) else {
                continue;
            };
            if self.started_turns.contains(&id) {
                continue;
            }
            self.started_turns.insert(id.clone());
            let finished = turn_finished(&turn);
            if let Some(items) = turn["items"].as_array() {
                for item in items {
                    if (finished || !item["completedAtMs"].is_null())
                        && let Some(item_id) = string(item, "id")
                    {
                        self.completed_items
                            .insert((id.clone(), item_id.to_owned()));
                    }
                }
            }
            self.turns.push(turn);
        }
    }

    pub(crate) fn as_slice(&self) -> &[Value] {
        &self.turns
    }

    pub(crate) fn delivery_needs_full(&self) -> bool {
        self.reset_delivery
    }

    pub(crate) fn delivery_changes(&self) -> Vec<Value> {
        self.changed
            .iter()
            .map(|&index| json!({"index":index,"turn":self.turns[index]}))
            .collect()
    }

    pub(crate) fn delivered(&mut self) {
        self.changed.clear();
        self.reset_delivery = false;
    }

    /// Apply a notification already routed to this thread. Unknown or malformed
    /// notifications leave the timeline unchanged.
    pub(crate) fn update(&mut self, method: &str, params: &Value) -> bool {
        let changed = self.update_inner(method, params);
        if changed {
            let id = string(params, "turnId").or_else(|| string(&params["turn"], "id"));
            if let Some(index) =
                id.and_then(|id| self.turns.iter().position(|t| string(t, "id") == Some(id)))
            {
                self.changed.insert(index);
            }
        }
        changed
    }

    fn update_inner(&mut self, method: &str, params: &Value) -> bool {
        match method {
            "turn/started" | "turn/completed" => self.update_turn(method, &params["turn"]),
            "item/started" | "item/completed" => self.update_item(method, params),
            "hook/started" | "hook/completed" => {
                let run = &params["run"];
                let (Some(turn_id), Some(id)) = (string(params, "turnId"), string(run, "id"))
                else {
                    return false;
                };
                let hooks = &mut self.turn_mut(turn_id)["hookStats"];
                if !hooks.is_object() {
                    *hooks = json!({});
                }
                if method == "hook/started" && !hooks[id].is_null() {
                    return false;
                }
                set_field(
                    hooks,
                    id,
                    json!({
                        "name":run["eventName"], "status":run["status"], "duration":run["durationMs"]
                    }),
                )
            }
            "turn/diff/updated" => {
                let (Some(id), Some(diff)) = (
                    string(params, "turnId"),
                    params.get("diff").and_then(Value::as_str),
                ) else {
                    return false;
                };
                let turn = self.turn_mut(id);
                set_field(turn, "diff", json!(diff))
            }
            "turn/plan/updated" => {
                let (Some(id), Some(plan)) = (
                    string(params, "turnId"),
                    params.get("plan").and_then(Value::as_array),
                ) else {
                    return false;
                };
                let turn = self.turn_mut(id);
                let mut changed = set_field(turn, "plan", json!(plan));
                if let Some(explanation) = params.get("explanation") {
                    changed |= set_field(turn, "planExplanation", explanation.clone());
                }
                changed
            }
            "item/agentMessage/delta" => self.append_text(params, "agentMessage", "text"),
            "item/plan/delta" => self.append_text(params, "plan", "text"),
            "item/commandExecution/outputDelta" => {
                self.append_text(params, "commandExecution", "aggregatedOutput")
            }
            "item/fileChange/outputDelta" => self.append_text(params, "fileChange", "output"),
            "item/reasoning/textDelta" => {
                self.append_reasoning(params, "content", "contentIndex", true)
            }
            "item/reasoning/summaryTextDelta" => {
                self.append_reasoning(params, "summary", "summaryIndex", true)
            }
            "item/reasoning/summaryPartAdded" => {
                self.append_reasoning(params, "summary", "summaryIndex", false)
            }
            "item/fileChange/patchUpdated" => {
                let Some(changes) = params.get("changes").and_then(Value::as_array) else {
                    return false;
                };
                let Some(item) = self.live_item(params, "fileChange") else {
                    return false;
                };
                set_field(item, "changes", json!(changes))
            }
            "item/mcpToolCall/progress" => {
                let Some(message) = params.get("message").and_then(Value::as_str) else {
                    return false;
                };
                let Some(item) = self.live_item(params, "mcpToolCall") else {
                    return false;
                };
                set_field(item, "progress", json!(message))
            }
            _ => false,
        }
    }

    fn turn_mut(&mut self, id: &str) -> &mut Value {
        let index = self
            .turns
            .iter()
            .position(|turn| string(turn, "id") == Some(id));
        let index = index.unwrap_or_else(|| {
            self.turns.push(json!({
                "id": id, "clientTurnId": null, "rootTurnId": null,
                "items": [], "itemsView": "full", "status": "inProgress",
                "error": null, "startedAt": null, "completedAt": null, "durationMs": null
            }));
            self.turns.len() - 1
        });
        &mut self.turns[index]
    }

    fn update_turn(&mut self, method: &str, incoming: &Value) -> bool {
        let Some(id) = string(incoming, "id") else {
            return false;
        };
        if !incoming.is_object() {
            return false;
        }
        let started = method == "turn/started";
        let already_started = self.started_turns.contains(id);
        let before = self
            .turns
            .iter()
            .find(|turn| string(turn, "id") == Some(id))
            .cloned();
        self.started_turns.insert(id.to_owned());
        let mut completed = Vec::new();
        let mut synthetic_removed = Vec::new();
        {
            let turn = self.turn_mut(id);
            if started && turn_finished(turn) {
                return false;
            }
            // A replayed start must never erase streamed content or reopen a turn.
            if !(started && already_started)
                && let Some(fields) = incoming.as_object()
            {
                for (key, value) in fields {
                    if key != "items" && key != "diff" && key != "plan" && key != "planExplanation"
                    {
                        turn[key.as_str()] = value.clone();
                    }
                }
            }
            if let Some(items) = incoming.get("items").and_then(Value::as_array) {
                for item in items {
                    let Some(item_id) = string(item, "id") else {
                        continue;
                    };
                    if let Some(index) = item_position(turn, item_id) {
                        if !started {
                            turn["items"][index] = item.clone();
                        }
                    } else {
                        push_item(turn, item.clone());
                    }
                    if !started || !item["completedAtMs"].is_null() {
                        completed.push((id.to_owned(), item_id.to_owned()));
                    }
                    if !started {
                        synthetic_removed.push((id.to_owned(), item_id.to_owned()));
                    }
                }
            }
            if !started && let Some(items) = turn["items"].as_array() {
                for item in items {
                    if let Some(item_id) = string(item, "id") {
                        completed.push((id.to_owned(), item_id.to_owned()));
                    }
                }
            }
        }
        self.completed_items.extend(completed);
        for key in synthetic_removed {
            self.synthetic_items.remove(&key);
        }
        before.as_ref()
            != self
                .turns
                .iter()
                .find(|turn| string(turn, "id") == Some(id))
    }

    fn update_item(&mut self, method: &str, params: &Value) -> bool {
        let (Some(turn_id), Some(item)) = (string(params, "turnId"), params.get("item")) else {
            return false;
        };
        let Some(item_id) = string(item, "id") else {
            return false;
        };
        if !item.is_object() || string(item, "type").is_none() {
            return false;
        }
        let key = (turn_id.to_owned(), item_id.to_owned());
        let completed = method == "item/completed";
        if !completed && self.completed_items.contains(&key) {
            return false;
        }
        let synthetic = self.synthetic_items.contains(&key);
        let mut item = item.clone();
        let timestamp = if completed {
            "completedAtMs"
        } else {
            "startedAtMs"
        };
        if let Some(value) = params.get(timestamp)
            && item.get(timestamp).is_none()
        {
            item[timestamp] = value.clone();
        }
        let turn = self.turn_mut(turn_id);
        if !completed && turn_finished(turn) {
            return false;
        }
        let changed = if let Some(index) = item_position(turn, item_id) {
            if completed {
                // Preserve the start timestamp if the completion omitted it.
                if item.get("startedAtMs").is_none()
                    && let Some(started) = turn["items"][index].get("startedAtMs")
                {
                    item["startedAtMs"] = started.clone();
                }
                if turn["items"][index] == item {
                    false
                } else {
                    turn["items"][index] = item;
                    true
                }
            } else if synthetic {
                // A delta can precede item/started. Keep its accumulated fields.
                let previous = turn["items"][index].clone();
                if string(&previous, "type") != string(&item, "type") {
                    return false;
                }
                if let Some(fields) = previous.as_object() {
                    for (field, value) in fields {
                        item[field.as_str()] = value.clone();
                    }
                }
                if previous == item {
                    false
                } else {
                    turn["items"][index] = item;
                    true
                }
            } else {
                false
            }
        } else {
            push_item(turn, item);
            true
        };
        self.synthetic_items.remove(&key);
        if completed {
            self.completed_items.insert(key);
        }
        changed
    }

    fn live_item(&mut self, params: &Value, kind: &str) -> Option<&mut Value> {
        let turn_id = string(params, "turnId")?;
        let item_id = string(params, "itemId")?;
        let key = (turn_id.to_owned(), item_id.to_owned());
        if self.completed_items.contains(&key) {
            return None;
        }
        let exists = self
            .turns
            .iter()
            .find(|turn| string(turn, "id") == Some(turn_id))
            .and_then(|turn| item_position(turn, item_id))
            .is_some();
        let turn = self.turn_mut(turn_id);
        if turn_finished(turn) {
            return None;
        }
        let index = match item_position(turn, item_id) {
            Some(index) => index,
            None => {
                push_item(turn, json!({"id": item_id, "type": kind}));
                turn["items"].as_array()?.len() - 1
            }
        };
        if string(&turn["items"][index], "type") != Some(kind) {
            return None;
        }
        if !exists {
            self.synthetic_items.insert(key);
        }
        Some(
            &mut self
                .turns
                .iter_mut()
                .find(|turn| string(turn, "id") == Some(turn_id))?["items"][index],
        )
    }

    fn append_text(&mut self, params: &Value, kind: &str, field: &str) -> bool {
        let Some(delta) = params.get("delta").and_then(Value::as_str) else {
            return false;
        };
        if delta.is_empty() {
            return false;
        }
        let Some(item) = self.live_item(params, kind) else {
            return false;
        };
        let slot = &mut item[field];
        if let Value::String(text) = slot {
            text.push_str(delta);
        } else {
            *slot = json!(delta);
        }
        true
    }

    fn append_reasoning(
        &mut self,
        params: &Value,
        field: &str,
        index_field: &str,
        has_delta: bool,
    ) -> bool {
        let Some(index) = params
            .get(index_field)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return false;
        };
        // Avoid allocating an unbounded array from a malformed notification.
        if index > 4096 {
            return false;
        }
        let delta = if has_delta {
            let Some(delta) = params.get("delta").and_then(Value::as_str) else {
                return false;
            };
            delta
        } else {
            ""
        };
        let Some(item) = self.live_item(params, "reasoning") else {
            return false;
        };
        if !item[field].is_array() {
            item[field] = json!([]);
        }
        let parts = item[field]
            .as_array_mut()
            .expect("reasoning field is an array");
        let grew = index >= parts.len();
        if grew {
            parts.resize(index + 1, json!(""));
        }
        if delta.is_empty() {
            return grew;
        }
        if let Value::String(text) = &mut parts[index] {
            text.push_str(delta);
        } else {
            parts[index] = json!(delta);
        }
        true
    }
}

fn string<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value.get(field)?.as_str().filter(|value| !value.is_empty())
}

fn turn_finished(turn: &Value) -> bool {
    matches!(
        string(turn, "status"),
        Some("completed" | "interrupted" | "failed")
    )
}

fn item_position(turn: &Value, id: &str) -> Option<usize> {
    turn.get("items")?
        .as_array()?
        .iter()
        .position(|item| string(item, "id") == Some(id))
}

fn push_item(turn: &mut Value, item: Value) {
    if !turn["items"].is_array() {
        turn["items"] = json!([]);
    }
    if let Some(items) = turn["items"].as_array_mut() {
        items.push(item);
    }
}

fn set_field(value: &mut Value, field: &str, new_value: Value) -> bool {
    if value.get(field) == Some(&new_value) {
        return false;
    }
    value[field] = new_value;
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn hook_summary_survives_completion_and_replay() {
        let mut turns = Turns::default();
        let event = json!({"turnId":"t","run":{"id":"a","eventName":"stop","durationMs":9,"entries":["private"]}});
        assert!(turns.update("hook/completed", &event));
        assert!(!turns.update("hook/started", &event));
        turns.update(
            "turn/completed",
            &json!({"turn":{"id":"t","status":"completed","items":[]}}),
        );
        let hook = &turns.as_slice()[0]["hookStats"]["a"];
        assert_eq!(hook["duration"], 9);
        assert!(hook.get("entries").is_none());
    }

    use super::*;

    fn delta(id: &str, item: &str, text: &str) -> Value {
        json!({"turnId": id, "itemId": item, "delta": text})
    }

    #[test]
    fn delivery_batches_only_changed_turns_and_resets_on_load() {
        let mut turns = Turns::default();
        turns.load(vec![
            json!({"id":"old","status":"completed","items":[]}),
            json!({"id":"live","status":"inProgress","items":[]}),
        ]);
        assert!(turns.delivery_needs_full());
        turns.delivered();
        assert!(!turns.delivery_needs_full());
        assert!(turns.update("item/agentMessage/delta", &delta("live", "m", "Hel")));
        assert!(turns.update("item/agentMessage/delta", &delta("live", "m", "lo")));
        assert!(turns.update(
            "turn/started",
            &json!({"turn":{"id":"next","status":"inProgress","items":[]}})
        ));
        let changes = turns.delivery_changes();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0]["index"], 1);
        assert_eq!(changes[0]["turn"]["items"][0]["text"], "Hello");
        assert_eq!(changes[1]["index"], 2);
        turns.delivered();
        assert!(turns.delivery_changes().is_empty());
        turns.load(vec![]);
        assert!(turns.delivery_needs_full());
        assert!(turns.delivery_changes().is_empty());
    }

    #[test]
    fn streams_then_reconciles_authoritative_items_and_replay() {
        let mut turns = Turns::default();
        assert!(turns.update("item/agentMessage/delta", &delta("t", "m", "Hel")));
        assert!(!turns.update(
            "turn/started",
            &json!({"turn": {"id": "t", "status": "inProgress", "items": []}})
        ));
        assert!(turns.update("item/started", &json!({"turnId": "t", "item": {"id": "m", "type": "agentMessage", "text": ""}, "startedAtMs": 1})));
        assert!(turns.update("item/agentMessage/delta", &delta("t", "m", "lo")));
        assert_eq!(turns.as_slice()[0]["items"][0]["text"], "Hello");
        let done = json!({"turnId": "t", "item": {"id": "m", "type": "agentMessage", "text": "Hello!"}, "completedAtMs": 2});
        assert!(turns.update("item/completed", &done));
        assert!(!turns.update("item/completed", &done));
        assert!(!turns.update("item/agentMessage/delta", &delta("t", "m", " late")));
        let completed = json!({"turn": {"id": "t", "status": "completed", "items": [{"id": "m", "type": "agentMessage", "text": "Hello!"}]}});
        assert!(turns.update("turn/completed", &completed));
        assert!(!turns.update("turn/completed", &completed));
        assert!(!turns.update(
            "turn/started",
            &json!({"turn": {"id": "t", "status": "inProgress", "items": []}})
        ));
        assert!(!turns.update("item/agentMessage/delta", &delta("t", "new", " late")));
        assert_eq!(turns.as_slice()[0]["status"], "completed");
        assert_eq!(turns.as_slice()[0]["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn resumes_independent_history_and_preserves_subagent_links() {
        let mut turns = Turns::default();
        let call = json!({"type": "collabAgentToolCall", "id": "c", "receiverThreadIds": ["child"], "agentsStates": {"child": {"status": "running"}}});
        turns.load(vec![
            json!({"id": "old", "status": "interrupted", "items": [call]}),
            json!({"id": "old", "status": "interrupted", "items": [call]}),
            json!({"id": "new", "status": "inProgress", "items": []}),
        ]);
        assert_eq!(turns.as_slice().len(), 2);
        assert!(!turns.update("item/agentMessage/delta", &delta("old", "m", "stale")));
        assert!(turns.update("item/agentMessage/delta", &delta("new", "m", "fresh")));
        assert!(turns.update(
            "turn/diff/updated",
            &json!({"turnId": "new", "diff": "+line"})
        ));
        assert!(!turns.update(
            "turn/diff/updated",
            &json!({"turnId": "new", "diff": "+line"})
        ));
        assert_eq!(
            turns.as_slice()[0]["items"][0]["receiverThreadIds"][0],
            "child"
        );
        assert_eq!(turns.as_slice()[1]["diff"], "+line");
        assert_eq!(turns.as_slice()[1]["items"][0]["text"], "fresh");
    }

    #[test]
    fn reasoning_command_patch_and_invalid_events() {
        let mut turns = Turns::default();
        assert!(turns.update(
            "item/reasoning/summaryPartAdded",
            &json!({"turnId": "t", "itemId": "r", "summaryIndex": 0})
        ));
        assert!(turns.update(
            "item/reasoning/summaryTextDelta",
            &json!({"turnId": "t", "itemId": "r", "summaryIndex": 0, "delta": "thinking"})
        ));
        assert!(turns.update(
            "item/reasoning/textDelta",
            &json!({"turnId": "t", "itemId": "r", "contentIndex": 1, "delta": "detail"})
        ));
        assert!(turns.update("item/commandExecution/outputDelta", &delta("t", "cmd", "a")));
        assert!(turns.update("item/commandExecution/outputDelta", &delta("t", "cmd", "a")));
        assert!(turns.update(
            "item/fileChange/patchUpdated",
            &json!({"turnId": "t", "itemId": "f", "changes": [{"path": "a", "diff": "+x"}]})
        ));
        assert!(!turns.update(
            "item/reasoning/textDelta",
            &json!({"turnId": "t", "itemId": "bad", "contentIndex": 1000000000, "delta": "x"})
        ));
        assert!(!turns.update(
            "item/agentMessage/delta",
            &json!({"turnId": "t", "itemId": "bad"})
        ));
        assert_eq!(turns.as_slice()[0]["items"][0]["summary"][0], "thinking");
        assert_eq!(turns.as_slice()[0]["items"][0]["content"][1], "detail");
        assert_eq!(turns.as_slice()[0]["items"][1]["aggregatedOutput"], "aa");
        assert_eq!(turns.as_slice()[0]["items"][2]["changes"][0]["path"], "a");
    }
}
