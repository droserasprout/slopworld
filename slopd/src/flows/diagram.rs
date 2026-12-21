//! A flow's diagram (`wire::FlowDiagram`), generated from its Starlark source.
//!
//! Pure over the parsed AST: no evaluation, no workspace state. Each top-level `def` becomes a
//! `function` node heading its own graph; `flow(main=...)` adds the `start` node pointing at the
//! main function. Inside a function, statements that do something a run would show become
//! nodes: API calls and calls of the module's own functions (`call`), waits, `ask.host`
//! (`ask`), `if` (`branch`), `for` (`loop`), `return` and `fail`. Statements that only compute
//! (assignments without calls, string building) leave no node. Edges carry `yes`/`no` out of a
//! branch, `next` into a loop body, `repeat` back to the loop and `exit` out of it.
//!
//! Lines are 1-based, so a run's `RunSummary.line` (the line of its current call) finds its node.
//! The check pipeline and flow reads fill `FlowSource.diagram` / `FlowCheckReply.diagram` with
//! this; a source that does not parse has an empty diagram (the diagnostics say why).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "flow reads and the check route fill diagrams (M2 wave 2a)"
    )
)]

use std::collections::HashSet;

use starlark::codemap::{Span, Spanned};
use starlark::syntax::AstModule;
use starlark::syntax::ast::{
    ArgumentP, AstExpr, AstLiteral, AstNoPayload, AstStmt, CallArgsP, ClauseP, ExprP, StmtP,
};

use super::api::dialect;
use crate::shared::wire::{FlowDiagram, FlowDiagramEdge, FlowDiagramNode};

/// Labels taken from source text are cut to this many characters.
const LABEL_CHARS: usize = 48;

/// Namespaces whose functions are API calls (`card.update`, `host.run`).
const NAMESPACES: &[&str] = &[
    "card", "task", "worker", "flows", "agent", "worktree", "checks", "ask", "notify", "host",
];

/// Namespace functions that declare (triggers) rather than act; they make no node.
const DECLARATIONS: &[(&str, &str)] = &[
    ("card", "created"),
    ("card", "moved"),
    ("card", "assigned"),
    ("card", "labeled"),
    ("card", "commented"),
    ("task", "finished"),
    ("task", "sent"),
    ("worktree", "created"),
    ("worktree", "removed"),
    ("worktree", "landed"),
    ("checks", "finished"),
];

/// Namespace functions that park the run until something holds.
const NAMESPACE_WAITS: &[(&str, &str)] = &[("card", "wait_column"), ("task", "wait_finished")];

/// Global functions that wait.
const GLOBAL_WAITS: &[&str] = &["wait_any", "wait_all", "wait_event", "sleep"];

/// Handle methods that act (`wt.rebase()`) or wait (`t.wait()`, `w.result()`).
const HANDLE_CALLS: &[&str] = &["rebase", "land", "remove"];
const HANDLE_WAITS: &[&str] = &["wait", "result"];

/// The diagram of a flow source; empty when it does not parse.
pub(crate) fn diagram(source: &str) -> FlowDiagram {
    match AstModule::parse("flow.star", source.to_owned(), &dialect()) {
        Ok(ast) => Builder::new(&ast).build(),
        Err(_) => FlowDiagram::default(),
    }
}

/// What a call does in a run, for its node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CallKind {
    Call,
    Wait,
    Ask,
    Fail,
}

impl CallKind {
    fn wire(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Wait => "wait",
            Self::Ask => "ask",
            Self::Fail => "fail",
        }
    }
}

/// Edges waiting for the next node: (from node, label).
type Frontier = Vec<(String, &'static str)>;

/// The innermost loop's node and the `break`s that leave it.
struct LoopScope {
    node: String,
    breaks: Frontier,
}

struct Builder<'a> {
    ast: &'a AstModule,
    /// The module's own top-level functions: calling one is a `call` node.
    functions: HashSet<String>,
    nodes: Vec<FlowDiagramNode>,
    edges: Vec<FlowDiagramEdge>,
    /// The function being walked.
    function: String,
    loops: Vec<LoopScope>,
}

impl<'a> Builder<'a> {
    fn new(ast: &'a AstModule) -> Self {
        let functions = top_level(ast)
            .filter_map(|stmt| match &**stmt {
                StmtP::Def(def) => Some(def.name.node.ident.clone()),
                _ => None,
            })
            .collect();
        Self {
            ast,
            functions,
            nodes: Vec::new(),
            edges: Vec::new(),
            function: String::new(),
            loops: Vec::new(),
        }
    }

    fn build(mut self) -> FlowDiagram {
        let mut heads = Vec::new();
        for stmt in top_level(self.ast) {
            if let StmtP::Def(def) = &**stmt {
                let name = def.name.node.ident.clone();
                let head = self.function_graph(&name, stmt, &def.body);
                heads.push((name, head));
            }
        }
        self.function.clear();
        for stmt in top_level(self.ast) {
            if let StmtP::Expression(expr) = &**stmt
                && let Some((title, main)) = flow_declaration(expr)
            {
                let start = self.node("start", title.unwrap_or_else(|| "start".to_owned()), expr);
                if let Some((_, head)) = heads.iter().find(|(name, _)| Some(name) == main.as_ref())
                {
                    self.edge(&start, head, "");
                }
            }
        }
        FlowDiagram {
            nodes: self.nodes,
            edges: self.edges,
        }
    }

    /// One function's graph: its `function` node, then its body. A body that can run off its
    /// end gets a `return` node at its last line.
    fn function_graph(&mut self, name: &str, def: &AstStmt, body: &AstStmt) -> String {
        name.clone_into(&mut self.function);
        self.loops.clear();
        let head = self.node("function", name.to_owned(), def);
        let out = self.stmt(body, vec![(head.clone(), "")]);
        if !out.is_empty() {
            let end = self.end_line(def);
            let ret = self.node_at("return", "return".to_owned(), end);
            self.connect(out, &ret);
        }
        head
    }

    /// Walk one statement from `incoming`; returns the edges that continue after it.
    fn stmt(&mut self, stmt: &AstStmt, incoming: Frontier) -> Frontier {
        match &**stmt {
            StmtP::Statements(list) => list
                .iter()
                .fold(incoming, |into, each| self.stmt(each, into)),
            StmtP::Expression(expr) => self.calls(expr, incoming),
            StmtP::Assign(assign) => self.calls(&assign.rhs, incoming),
            StmtP::AssignModify(_, _, expr) => self.calls(expr, incoming),
            StmtP::Return(expr) => {
                let into = match expr {
                    Some(expr) => self.calls(expr, incoming),
                    None => incoming,
                };
                let label = match expr {
                    Some(expr) => format!("return {}", self.text(expr)),
                    None => "return".to_owned(),
                };
                let node = self.node("return", clip(&label), stmt);
                self.connect(into, &node);
                Vec::new()
            }
            StmtP::If(cond, body) => self.branch(stmt, cond, body, None, incoming),
            StmtP::IfElse(cond, arms) => self.branch(stmt, cond, &arms.0, Some(&arms.1), incoming),
            StmtP::For(each) => {
                let into = self.calls(&each.over, incoming);
                if !acts(&each.body, &self.functions) {
                    return into;
                }
                let label = format!(
                    "for {} in {}",
                    self.text_of(each.var.span),
                    self.text(&each.over)
                );
                let node = self.node("loop", clip(&label), stmt);
                self.connect(into, &node);
                self.loops.push(LoopScope {
                    node: node.clone(),
                    breaks: Vec::new(),
                });
                let out = self.stmt(&each.body, vec![(node.clone(), "next")]);
                let breaks = self
                    .loops
                    .pop()
                    .map(|scope| scope.breaks)
                    .unwrap_or_default();
                for (from, label) in out {
                    self.edge(
                        &from,
                        &node,
                        if label.is_empty() { "repeat" } else { label },
                    );
                }
                let mut after = vec![(node, "exit")];
                after.extend(breaks);
                after
            }
            StmtP::Break => {
                if let Some(scope) = self.loops.last_mut() {
                    scope.breaks.extend(incoming);
                }
                Vec::new()
            }
            StmtP::Continue => {
                if let Some(node) = self.loops.last().map(|scope| scope.node.clone()) {
                    for (from, label) in incoming {
                        self.edge(
                            &from,
                            &node,
                            if label.is_empty() { "repeat" } else { label },
                        );
                    }
                }
                Vec::new()
            }
            // Nested functions run only when called; their calls are not this path's.
            StmtP::Def(_) | StmtP::Pass | StmtP::Load(_) => incoming,
        }
    }

    /// An `if`: its condition's calls, then a `branch` node with `yes` and `no` arms. A branch
    /// whose arms do nothing a run would show is left out.
    fn branch(
        &mut self,
        stmt: &AstStmt,
        cond: &AstExpr,
        then: &AstStmt,
        otherwise: Option<&AstStmt>,
        incoming: Frontier,
    ) -> Frontier {
        let into = self.calls(cond, incoming);
        if !acts(then, &self.functions) && !otherwise.is_some_and(|arm| acts(arm, &self.functions))
        {
            return into;
        }
        let node = self.node("branch", clip(&self.text(cond)), stmt);
        self.connect(into, &node);
        let mut out = self.stmt(then, vec![(node.clone(), "yes")]);
        match otherwise {
            Some(arm) => out.extend(self.stmt(arm, vec![(node, "no")])),
            None => out.push((node, "no")),
        }
        out
    }

    /// The calls an expression makes, in evaluation order, as a chain of nodes.
    fn calls(&mut self, expr: &AstExpr, incoming: Frontier) -> Frontier {
        let mut found = Vec::new();
        collect_calls(expr, &self.functions, &mut found);
        let mut into = incoming;
        for (kind, label, call) in found {
            let node = self.node(kind.wire(), label, call);
            self.connect(into, &node);
            // `fail()` ends the run: nothing follows it.
            into = if kind == CallKind::Fail {
                Vec::new()
            } else {
                vec![(node, "")]
            };
        }
        into
    }

    fn node<T>(&mut self, kind: &str, label: String, at: &Spanned<T>) -> String {
        let line = self.line(at.span);
        self.node_at(kind, label, line)
    }

    fn node_at(&mut self, kind: &str, label: String, line: u32) -> String {
        let id = format!("n{}", self.nodes.len());
        self.nodes.push(FlowDiagramNode {
            id: id.clone(),
            kind: kind.to_owned(),
            label,
            line,
            function: self.function.clone(),
        });
        id
    }

    fn edge(&mut self, from: &str, to: &str, label: &str) {
        self.edges.push(FlowDiagramEdge {
            from: from.to_owned(),
            to: to.to_owned(),
            label: label.to_owned(),
        });
    }

    fn connect(&mut self, from: Frontier, to: &str) {
        for (node, label) in from {
            self.edge(&node, to, label);
        }
    }

    /// The 1-based line a span starts on.
    fn line(&self, span: Span) -> u32 {
        let line = self.ast.file_span(span).resolve_span().begin.line;
        u32::try_from(line).map_or(u32::MAX, |line| line.saturating_add(1))
    }

    /// The 1-based line a statement ends on.
    fn end_line(&self, stmt: &AstStmt) -> u32 {
        let line = self.ast.file_span(stmt.span).resolve_span().end.line;
        u32::try_from(line).map_or(u32::MAX, |line| line.saturating_add(1))
    }

    fn text(&self, expr: &AstExpr) -> String {
        self.text_of(expr.span)
    }

    /// Source text on one line: runs of whitespace (newlines included) read as one space.
    fn text_of(&self, span: Span) -> String {
        self.ast
            .file_span(span)
            .source_span()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The module's top-level statements.
fn top_level(ast: &AstModule) -> impl Iterator<Item = &AstStmt> {
    let list: &[AstStmt] = match &**ast.statement() {
        StmtP::Statements(list) => list,
        _ => std::slice::from_ref(ast.statement()),
    };
    list.iter()
}

/// `flow(name="...", main=NAME, ...)`: its declared name and main function, when literal.
fn flow_declaration(expr: &AstExpr) -> Option<(Option<String>, Option<String>)> {
    let ExprP::Call(callee, args) = &**expr else {
        return None;
    };
    if !matches!(&***callee, ExprP::Identifier(ident) if ident.node.ident == "flow") {
        return None;
    }
    let named = |wanted: &str| {
        args.args.iter().find_map(|arg| match &**arg {
            ArgumentP::Named(name, value) if name.node == wanted => Some(value),
            _ => None,
        })
    };
    let title = named("name").and_then(|value| match &**value {
        ExprP::Literal(AstLiteral::String(text)) => Some(text.node.clone()),
        _ => None,
    });
    let main = named("main").and_then(|value| match &**value {
        ExprP::Identifier(ident) => Some(ident.node.ident.clone()),
        _ => None,
    });
    Some((title, main))
}

/// Whether a statement contains anything that makes a node or moves control.
fn acts(stmt: &AstStmt, functions: &HashSet<String>) -> bool {
    let has_calls = |expr: &AstExpr| {
        let mut found = Vec::new();
        collect_calls(expr, functions, &mut found);
        !found.is_empty()
    };
    match &**stmt {
        StmtP::Break | StmtP::Continue | StmtP::Return(_) => true,
        StmtP::Pass | StmtP::Load(_) | StmtP::Def(_) => false,
        StmtP::Expression(expr) => has_calls(expr),
        StmtP::Assign(assign) => has_calls(&assign.rhs),
        StmtP::AssignModify(_, _, expr) => has_calls(expr),
        StmtP::Statements(list) => list.iter().any(|each| acts(each, functions)),
        StmtP::If(cond, body) => has_calls(cond) || acts(body, functions),
        StmtP::IfElse(cond, arms) => {
            has_calls(cond) || acts(&arms.0, functions) || acts(&arms.1, functions)
        }
        StmtP::For(each) => has_calls(&each.over) || acts(&each.body, functions),
    }
}

/// Calls in `expr` that make nodes, in evaluation order: a call's receiver and arguments
/// before the call itself.
fn collect_calls<'e>(
    expr: &'e AstExpr,
    functions: &HashSet<String>,
    found: &mut Vec<(CallKind, String, &'e AstExpr)>,
) {
    match &**expr {
        ExprP::Call(callee, args) => {
            if let ExprP::Dot(receiver, _) = &***callee {
                collect_calls(receiver, functions, found);
            }
            for arg in &args.args {
                match &**arg {
                    ArgumentP::Positional(value)
                    | ArgumentP::Named(_, value)
                    | ArgumentP::Args(value)
                    | ArgumentP::KwArgs(value) => collect_calls(value, functions, found),
                }
            }
            if let Some((kind, label)) = classify(callee, args, functions) {
                found.push((kind, label, expr));
            }
        }
        ExprP::Tuple(items) | ExprP::List(items) => {
            for item in items {
                collect_calls(item, functions, found);
            }
        }
        ExprP::Dict(pairs) => {
            for (key, value) in pairs {
                collect_calls(key, functions, found);
                collect_calls(value, functions, found);
            }
        }
        ExprP::Dot(inner, _)
        | ExprP::Not(inner)
        | ExprP::Minus(inner)
        | ExprP::Plus(inner)
        | ExprP::BitNot(inner) => collect_calls(inner, functions, found),
        ExprP::Index(pair) => {
            collect_calls(&pair.0, functions, found);
            collect_calls(&pair.1, functions, found);
        }
        ExprP::Index2(parts) => {
            collect_calls(&parts.0, functions, found);
            collect_calls(&parts.1, functions, found);
            collect_calls(&parts.2, functions, found);
        }
        ExprP::Slice(inner, start, stop, step) => {
            collect_calls(inner, functions, found);
            for part in [start, stop, step].into_iter().flatten() {
                collect_calls(part, functions, found);
            }
        }
        ExprP::Op(left, _, right) => {
            collect_calls(left, functions, found);
            collect_calls(right, functions, found);
        }
        // `a if cond else b`: the condition first; both arms show, in source order.
        ExprP::If(parts) => {
            collect_calls(&parts.1, functions, found);
            collect_calls(&parts.0, functions, found);
            collect_calls(&parts.2, functions, found);
        }
        ExprP::ListComprehension(item, first, clauses) => {
            collect_calls(&first.over, functions, found);
            collect_clauses(clauses, functions, found);
            collect_calls(item, functions, found);
        }
        ExprP::DictComprehension(pair, first, clauses) => {
            collect_calls(&first.over, functions, found);
            collect_clauses(clauses, functions, found);
            collect_calls(&pair.0, functions, found);
            collect_calls(&pair.1, functions, found);
        }
        ExprP::FString(fstring) => {
            for part in &fstring.expressions {
                collect_calls(part, functions, found);
            }
        }
        // A lambda's body runs when called, not here.
        ExprP::Lambda(_) | ExprP::Identifier(_) | ExprP::Literal(_) => {}
    }
}

fn collect_clauses<'e>(
    clauses: &'e [ClauseP<AstNoPayload>],
    functions: &HashSet<String>,
    found: &mut Vec<(CallKind, String, &'e AstExpr)>,
) {
    for clause in clauses {
        match clause {
            ClauseP::For(each) => collect_calls(&each.over, functions, found),
            ClauseP::If(cond) => collect_calls(cond, functions, found),
        }
    }
}

/// What a call is in a run, and its label; None for calls that only compute (`len`, `"".join`).
fn classify(
    callee: &AstExpr,
    args: &CallArgsP<AstNoPayload>,
    functions: &HashSet<String>,
) -> Option<(CallKind, String)> {
    match &**callee {
        ExprP::Identifier(ident) => {
            let name = ident.node.ident.as_str();
            let kind = if name == "fail" {
                CallKind::Fail
            } else if GLOBAL_WAITS.contains(&name) {
                CallKind::Wait
            } else if name == "prompt" || functions.contains(name) {
                CallKind::Call
            } else {
                return None;
            };
            let label = match (kind, fail_message(args)) {
                (CallKind::Fail, Some(message)) => clip(&format!("fail: {message}")),
                _ => name.to_owned(),
            };
            Some((kind, label))
        }
        ExprP::Dot(receiver, method) => {
            let method = method.node.as_str();
            if let ExprP::Identifier(ns) = &***receiver
                && NAMESPACES.contains(&ns.node.ident.as_str())
            {
                let ns = ns.node.ident.as_str();
                if DECLARATIONS.contains(&(ns, method)) {
                    return None;
                }
                let kind = if (ns, method) == ("ask", "host") {
                    CallKind::Ask
                } else if NAMESPACE_WAITS.contains(&(ns, method)) || waits(args) {
                    CallKind::Wait
                } else {
                    CallKind::Call
                };
                return Some((kind, format!("{ns}.{method}")));
            }
            // `list.remove(x)` takes an argument; a worktree's `remove()` takes none.
            let kind = if HANDLE_WAITS.contains(&method) {
                CallKind::Wait
            } else if HANDLE_CALLS.contains(&method)
                && !(method == "remove" && !args.args.is_empty())
            {
                CallKind::Call
            } else {
                return None;
            };
            let label = match &***receiver {
                ExprP::Identifier(ident) => format!("{}.{method}", ident.node.ident),
                _ => method.to_owned(),
            };
            Some((kind, label))
        }
        _ => None,
    }
}

/// `wait=True` among a call's arguments: it blocks until the task is done.
fn waits(args: &CallArgsP<AstNoPayload>) -> bool {
    args.args.iter().any(|arg| {
        matches!(&**arg, ArgumentP::Named(name, value)
            if name.node == "wait" && matches!(&**value, ExprP::Identifier(ident) if ident.node.ident == "True"))
    })
}

/// `fail("literal")`: the literal.
fn fail_message(args: &CallArgsP<AstNoPayload>) -> Option<String> {
    args.args.first().and_then(|arg| match &**arg {
        ArgumentP::Positional(value) => match &**value {
            ExprP::Literal(AstLiteral::String(text)) => Some(text.node.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// A label cut to `LABEL_CHARS` characters, with an ellipsis when cut.
fn clip(text: &str) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(LABEL_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
#[path = "diagram_tests.rs"]
mod tests;
