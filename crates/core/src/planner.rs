use std::collections::{BTreeSet, HashMap, HashSet};

use thiserror::Error;

use crate::config::ServiceSpec;
use crate::model::ServiceId;

/// Errors detected while ordering service dependencies.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("duplicate service id `{0}` in startup plan")]
    DuplicateService(ServiceId),
    #[error("service `{service}` depends on unknown service `{dependency}`")]
    UnknownDependency {
        service: ServiceId,
        dependency: ServiceId,
    },
    #[error("dependency cycle detected involving: {0:?}")]
    CycleDetected(Vec<ServiceId>),
}

/// Groups all services into deterministic topological waves where dependencies appear first.
pub fn plan_startup_waves(services: &[ServiceSpec]) -> Result<Vec<Vec<ServiceId>>, PlanError> {
    let all_indices: Vec<usize> = (0..services.len()).collect();
    compute_waves_for_indices(services, &all_indices)
}

/// Returns a flat topological startup sequence (`depends_on` items appear before dependents).
pub fn plan_startup_order(services: &[ServiceSpec]) -> Result<Vec<ServiceId>, PlanError> {
    let waves = plan_startup_waves(services)?;
    Ok(waves.into_iter().flatten().collect())
}

/// Computes topological startup waves restricted to `targets` and their transitive dependencies.
pub fn plan_subset_waves(
    services: &[ServiceSpec],
    targets: &[ServiceId],
) -> Result<Vec<Vec<ServiceId>>, PlanError> {
    let index_by_id = index_services(services)?;
    let mut included = BTreeSet::new();
    let mut stack: Vec<usize> = Vec::new();

    for target in targets {
        if let Some(&idx) = index_by_id.get(target)
            && included.insert(idx)
        {
            stack.push(idx);
        }
    }

    while let Some(idx) = stack.pop() {
        for dep in &services[idx].depends_on {
            let Some(&dep_idx) = index_by_id.get(dep) else {
                return Err(PlanError::UnknownDependency {
                    service: services[idx].id.clone(),
                    dependency: dep.clone(),
                });
            };
            if included.insert(dep_idx) {
                stack.push(dep_idx);
            }
        }
    }

    let subset_indices: Vec<usize> = included.into_iter().collect();
    compute_waves_for_indices(services, &subset_indices)
}

fn index_services(services: &[ServiceSpec]) -> Result<HashMap<&ServiceId, usize>, PlanError> {
    let mut index_by_id = HashMap::with_capacity(services.len());
    for (idx, service) in services.iter().enumerate() {
        if index_by_id.insert(&service.id, idx).is_some() {
            return Err(PlanError::DuplicateService(service.id.clone()));
        }
    }
    Ok(index_by_id)
}

fn compute_waves_for_indices(
    services: &[ServiceSpec],
    active_indices: &[usize],
) -> Result<Vec<Vec<ServiceId>>, PlanError> {
    let index_by_id = index_services(services)?;
    let active_set: HashSet<usize> = active_indices.iter().copied().collect();

    let mut in_degree: HashMap<usize, usize> = HashMap::with_capacity(active_indices.len());
    let mut dependents: HashMap<usize, Vec<usize>> = HashMap::with_capacity(active_indices.len());

    for &idx in active_indices {
        let mut unique_deps = HashSet::new();
        for dep in &services[idx].depends_on {
            let Some(&dep_idx) = index_by_id.get(dep) else {
                return Err(PlanError::UnknownDependency {
                    service: services[idx].id.clone(),
                    dependency: dep.clone(),
                });
            };
            if active_set.contains(&dep_idx) && unique_deps.insert(dep_idx) {
                dependents.entry(dep_idx).or_default().push(idx);
            }
        }
        in_degree.insert(idx, unique_deps.len());
    }

    let mut ready: BTreeSet<usize> = active_indices
        .iter()
        .copied()
        .filter(|idx| in_degree.get(idx).copied().unwrap_or(0) == 0)
        .collect();

    let mut waves = Vec::new();
    let mut visited = 0usize;

    while !ready.is_empty() {
        let current_wave: Vec<usize> = ready.iter().copied().collect();
        ready.clear();

        let mut wave_ids = Vec::with_capacity(current_wave.len());
        for idx in current_wave {
            visited += 1;
            wave_ids.push(services[idx].id.clone());

            if let Some(children) = dependents.get(&idx) {
                for &child_idx in children {
                    if let Some(degree) = in_degree.get_mut(&child_idx) {
                        *degree -= 1;
                        if *degree == 0 {
                            ready.insert(child_idx);
                        }
                    }
                }
            }
        }
        waves.push(wave_ids);
    }

    if visited != active_indices.len() {
        let cycle_members: Vec<ServiceId> = active_indices
            .iter()
            .copied()
            .filter(|idx| in_degree.get(idx).copied().unwrap_or(0) > 0)
            .map(|idx| services[idx].id.clone())
            .collect();
        return Err(PlanError::CycleDetected(cycle_members));
    }

    Ok(waves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ServiceMode;

    #[test]
    fn dag_orders_dependencies_before_dependents() {
        let services = vec![
            ServiceSpec::new("tunnel", "Tunnel", ServiceMode::Managed)
                .with_depends_on(vec!["api".into()]),
            ServiceSpec::new("api", "API", ServiceMode::Managed)
                .with_depends_on(vec!["db".into(), "cache".into()]),
            ServiceSpec::new("db", "Database", ServiceMode::MonitorOnly),
            ServiceSpec::new("cache", "Redis", ServiceMode::Managed),
        ];

        let waves = plan_startup_waves(&services).expect("valid DAG");
        assert_eq!(
            waves,
            vec![
                vec![ServiceId::from("db"), ServiceId::from("cache")],
                vec![ServiceId::from("api")],
                vec![ServiceId::from("tunnel")],
            ]
        );

        let flat = plan_startup_order(&services).expect("valid order");
        let pos = |id: &str| {
            flat.iter()
                .position(|item| item.as_str() == id)
                .expect("present")
        };
        assert!(pos("db") < pos("api"));
        assert!(pos("cache") < pos("api"));
        assert!(pos("api") < pos("tunnel"));
    }

    #[test]
    fn unknown_dependency_is_rejected() {
        let services = vec![
            ServiceSpec::new("api", "API", ServiceMode::Managed)
                .with_depends_on(vec!["missing".into()]),
        ];

        let err = plan_startup_order(&services).expect_err("unknown dependency must fail");
        assert_eq!(
            err,
            PlanError::UnknownDependency {
                service: "api".into(),
                dependency: "missing".into(),
            }
        );
    }

    #[test]
    fn dependency_cycle_is_rejected() {
        let services = vec![
            ServiceSpec::new("a", "Service A", ServiceMode::Managed)
                .with_depends_on(vec!["b".into()]),
            ServiceSpec::new("b", "Service B", ServiceMode::Managed)
                .with_depends_on(vec!["a".into()]),
        ];

        let err = plan_startup_order(&services).expect_err("cycle must fail");
        assert!(matches!(err, PlanError::CycleDetected(_)));
    }
}
