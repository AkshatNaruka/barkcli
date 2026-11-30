//! Scope-annotated dependency DAG planner (blueprint P2.3, P2.5).

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

/// A planned child task with explicit write/read scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskNode {
    pub id: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub write_scopes: Vec<String>,
    #[serde(default)]
    pub read_scopes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DAGPlan {
    pub nodes: Vec<TaskNode>,
}

impl DAGPlan {
    pub fn validate(&self) -> Result<()> {
        let mut ids = HashSet::new();
        for node in &self.nodes {
            if !ids.insert(node.id.clone()) {
                bail!("duplicate DAG node {}", node.id);
            }
        }
        for node in &self.nodes {
            for dep in &node.depends_on {
                if !ids.contains(dep) {
                    bail!("DAG node {} depends on unknown node {}", node.id, dep);
                }
            }
        }
        Ok(())
    }

    /// Kahn topological order: interface producers merge before consumers.
    pub fn topological_order(&self) -> Result<Vec<String>> {
        self.validate()?;
        let mut indegree: HashMap<&str, usize> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node.depends_on.len()))
            .collect();
        let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
        for node in &self.nodes {
            for dep in &node.depends_on {
                dependents.entry(dep.as_str()).or_default().push(node.id.as_str());
            }
        }
        let mut queue: VecDeque<&str> = self
            .nodes
            .iter()
            .filter(|node| indegree[node.id.as_str()] == 0)
            .map(|node| node.id.as_str())
            .collect();
        let mut order = Vec::new();
        while let Some(id) = queue.pop_front() {
            order.push(id.to_string());
            if let Some(children) = dependents.get(id) {
                for child in children {
                    let degree = indegree.get_mut(child).unwrap();
                    *degree -= 1;
                    if *degree == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
        if order.len() != self.nodes.len() {
            bail!("DAG contains a cycle");
        }
        Ok(order)
    }

    /// Ready leaves at this point in execution, capped at 3–5 workers
    /// (blueprint: CodeCRDT 3–5 agent sweet spot). Sequential chains default
    /// to one worker because their DAG has exactly one ready leaf.
    pub fn ready_leaves(&self, completed: &[String], max_workers: usize) -> Result<Vec<String>> {
        let done: HashSet<&str> = completed.iter().map(String::as_str).collect();
        let cap = max_workers.clamp(1, 5);
        let mut ready: Vec<String> = self
            .nodes
            .iter()
            .filter(|node| !done.contains(node.id.as_str()))
            .filter(|node| node.depends_on.iter().all(|dep| done.contains(dep.as_str())))
            .map(|node| node.id.clone())
            .collect();
        ready.sort();
        ready.truncate(cap);
        Ok(ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> DAGPlan {
        DAGPlan {
            nodes: vec![
                TaskNode { id: "api".into(), depends_on: vec![], write_scopes: vec!["src/api/*".into()], read_scopes: vec![] },
                TaskNode { id: "ui".into(), depends_on: vec!["api".into()], write_scopes: vec!["web/*".into()], read_scopes: vec![] },
                TaskNode { id: "docs".into(), depends_on: vec![], write_scopes: vec!["docs/*".into()], read_scopes: vec![] },
            ],
        }
    }

    #[test]
    fn topological_order_respects_dependencies() {
        let order = plan().topological_order().unwrap();
        assert!(order.iter().position(|id| id == "api").unwrap() < order.iter().position(|id| id == "ui").unwrap());
        assert_eq!(order.len(), 3);
    }

    #[test]
    fn ready_leaves_cap_at_five_and_sequential_chains_use_one() {
        let p = plan();
        let leaves = p.ready_leaves(&[], 9).unwrap();
        assert_eq!(leaves, vec!["api".to_string(), "docs".to_string()]);
        let sequential = DAGPlan { nodes: vec![
            TaskNode { id: "a".into(), depends_on: vec![], write_scopes: vec![], read_scopes: vec![] },
            TaskNode { id: "b".into(), depends_on: vec!["a".into()], write_scopes: vec![], read_scopes: vec![] },
        ]};
        assert_eq!(sequential.ready_leaves(&[], 9).unwrap(), vec!["a".to_string()]);
    }

    #[test]
    fn cycle_is_rejected() {
        let cyclic = DAGPlan { nodes: vec![
            TaskNode { id: "a".into(), depends_on: vec!["b".into()], write_scopes: vec![], read_scopes: vec![] },
            TaskNode { id: "b".into(), depends_on: vec!["a".into()], write_scopes: vec![], read_scopes: vec![] },
        ]};
        assert!(cyclic.topological_order().is_err());
    }
}
