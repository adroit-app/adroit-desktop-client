//! What a link connects to: the environment it asks its server's work host
//! for, and which server that is.

use std::path::Path;

use adroit_connect::Target;
use adroit_connect::environments::{Binding, Environment};
use adroit_model::EnvironmentId;

/// The environment a link asks for, and the server it links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Route {
    /// The environment the work along the route belongs to.
    pub(crate) environment: EnvironmentId,
    pub(crate) scope: Option<String>,
    pub(crate) toward: Result<Toward, String>,
}

/// The server a link links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Toward {
    /// The server of the instance `work` on this machine.
    Local { work: String },
    /// A server on a work machine, paired over Adroit Link.
    Remote(Target),
}

impl Toward {
    /// The server of this process's own instance.
    pub(crate) fn own() -> Toward {
        Toward::Local {
            work: adroit_model::paths::instance(),
        }
    }

    /// The target that names the server, and the instance whose server it
    /// is on this machine.
    pub(crate) fn target(&self) -> (Target, &str) {
        match self {
            Toward::Local { work } => (Target::Local, work),
            Toward::Remote(target) => (target.clone(), "default"),
        }
    }
}

impl Route {
    /// The route this process's instance has selected: its environment's
    /// binding, or else the target `execution` names with no environment.
    pub(crate) fn selected(execution: &Path) -> Route {
        match adroit_connect::environments::active() {
            Ok(Some(binding)) => Route::bound(&binding),
            Ok(None) => Route::unbound(Target::load(execution), Toward::own()),
            Err(text) => Route {
                environment: EnvironmentId::unbound(),
                scope: None,
                toward: Err(text),
            },
        }
    }

    /// The route `binding` names.
    pub(crate) fn bound(binding: &Binding) -> Route {
        let toward = match &binding.target {
            Target::Local => Toward::Local {
                work: binding
                    .work_instance
                    .clone()
                    .unwrap_or_else(|| "default".into()),
            },
            target => Toward::Remote(target.clone()),
        };
        Route {
            environment: EnvironmentId::new(&binding.environment),
            scope: binding.scope.clone(),
            toward: Ok(toward),
        }
    }

    /// The route to `environment`, shown in a window of the instance
    /// `instance` beside its own, as that instance's binding to it would
    /// name it.
    pub(crate) fn shown(environment: &Environment, instance: &str) -> Result<Route, String> {
        Ok(Route::bound(&environment.bind(instance)?))
    }

    /// The route an instance without an environment takes to `target`, its
    /// own server being `own`.
    pub(crate) fn unbound(target: Result<Target, String>, own: Toward) -> Route {
        Route {
            environment: EnvironmentId::unbound(),
            scope: None,
            toward: target.map(|target| match target {
                Target::Local => own,
                target => Toward::Remote(target),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(target: Target, scope: Option<&str>, work: Option<&str>) -> Binding {
        Binding {
            environment: "env".into(),
            name: "Env".into(),
            target,
            scope: scope.map(Into::into),
            client: "client".into(),
            work_instance: work.map(Into::into),
        }
    }

    fn own() -> Toward {
        Toward::Local {
            work: "client".into(),
        }
    }

    fn native() -> Target {
        Target::Native {
            address: "work.example:7100".into(),
            server: "fingerprint".into(),
        }
    }

    #[test]
    fn a_scoped_local_environment_reaches_its_work_instances_server_and_asks_for_its_scope() {
        let route = Route::bound(&binding(Target::Local, Some("scope-a"), Some("work")));
        assert_eq!(
            route,
            Route {
                environment: EnvironmentId::new("env"),
                scope: Some("scope-a".into()),
                toward: Ok(Toward::Local {
                    work: "work".into()
                }),
            }
        );
    }

    #[test]
    fn a_local_environment_with_no_work_instance_reaches_the_default_instances_server() {
        let route = Route::bound(&binding(Target::Local, Some("scope-a"), None));
        assert_eq!(
            route.toward,
            Ok(Toward::Local {
                work: "default".into()
            })
        );
        assert_eq!(route.toward.unwrap().target(), (Target::Local, "default"));
    }

    #[test]
    fn an_environment_on_a_work_machine_goes_there_and_asks_for_its_scope() {
        let route = Route::bound(&binding(native(), Some("scope-a"), None));
        assert_eq!(
            route,
            Route {
                environment: EnvironmentId::new("env"),
                scope: Some("scope-a".into()),
                toward: Ok(Toward::Remote(native())),
            }
        );
    }

    #[test]
    fn an_environment_shown_beside_the_window_s_own_is_reached_as_its_binding_from_this_instance() {
        let mut environment = Environment::new("There", Target::Local);
        environment.work_instance = Some("work".into());
        let route = Route::shown(&environment, "client").unwrap();
        assert_eq!(
            route,
            Route {
                environment: EnvironmentId::new(&environment.id),
                scope: environment.scope.clone(),
                toward: Ok(Toward::Local {
                    work: "work".into()
                }),
            }
        );
        let paired = Target::Native {
            address: "work.example:7100".into(),
            server: "ab".repeat(32),
        };
        let remote = Environment::new("Remote", paired.clone());
        assert_eq!(
            Route::shown(&remote, "client").unwrap().toward,
            Ok(Toward::Remote(paired))
        );
    }

    #[test]
    fn a_bound_route_s_work_is_known_by_its_environment_and_an_unbound_one_s_by_none() {
        let bound = Route::bound(&binding(native(), Some("scope-a"), None));
        assert_eq!(bound.environment, EnvironmentId::new("env"));
        let unbound = Route::unbound(Ok(Target::Local), own());
        assert_eq!(unbound.environment, EnvironmentId::unbound());
    }

    #[test]
    fn without_an_environment_the_execution_target_is_followed_with_no_scope() {
        assert_eq!(
            Route::unbound(Ok(Target::Local), own()),
            Route {
                environment: EnvironmentId::unbound(),
                scope: None,
                toward: Ok(own()),
            }
        );
        assert_eq!(
            Route::unbound(Ok(native()), own()).toward,
            Ok(Toward::Remote(native()))
        );
        assert_eq!(
            Route::unbound(Err("unreadable".into()), own()).toward,
            Err("unreadable".into())
        );
    }
}
