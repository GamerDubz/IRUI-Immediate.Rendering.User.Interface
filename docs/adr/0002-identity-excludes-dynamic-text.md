# ADR 0002 — Widget identity excludes dynamic text; scope/key for stability

Status: accepted (M4; original text-in-hash scheme from M0 superseded)

## Context

Retained rendering needs stable widget identity across frames. The first
scheme hashed `(parent, kind, text, sibling_index)`. That breaks stateful
widgets whose *content* is dynamic: a text input's text changes per
keystroke and a button toggling "Connect"→"Disconnect" would mint a new
identity every change, dropping focus, hover and pointer capture.
Sibling-index-only identity has the complementary flaw: inserting a
sibling above (e.g. a conditional banner) shifts every following index.

## Decision

- Node id = `hash(parent, kind, sibling_index)`, or
  `hash(parent, kind, key)` when the widget is keyed. Dynamic text/content
  is **never** part of identity; text changes are detected by the node's
  own-hash during diffing (see ADR 0004).
- `ui.key(k)` keys the next created widget (position-independent identity).
- `ui.scope(name, f)` wraps its subtree in a transparent container keyed
  by the scope name, so insertions *outside* the scope cannot shift ids
  inside it.

## Consequences

- Typing, label toggles and hover survive content changes.
- Dynamic lists that reorder/insert still need explicit `key()` calls;
  without them the failure mode is a layout-cache miss + union damage
  (correct pixels, slower frame), never corrupted state.
- `node_id_peek` must mirror `push_node` exactly (enforced by tests using
  peek-based widgets: button, checkbox, slider, custom).

## Alternatives considered

- Text-in-hash (rejected: identity churn per keystroke).
- Mandatory explicit ids everywhere (rejected: unusable in immediate mode).
- Heuristic widget matching by similarity (rejected: mis-attachment bugs
  are worse than cache misses).
