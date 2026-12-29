//! Replace a complete catalog at once on a configuration reload.
use super::{MonoizeProvider, RoutingCatalog};
use crate::urp::capabilities::{CapabilityCatalog, ModelAliasRule, ModelCapabilityRule};
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct Routes(Arc<RwLock<MemoryRoutingState>>);

struct MemoryRoutingState {
    providers: Vec<MonoizeProvider>,
    catalog: Arc<RoutingCatalog>,
}

impl MemoryRoutingState {
    fn new(providers: Vec<MonoizeProvider>, advertise_models: &[String]) -> Self {
        let catalog = RoutingCatalog::build_with_advertised(providers.clone(), advertise_models);
        Self {
            providers,
            catalog: Arc::new(catalog),
        }
    }
}

impl Routes {
    pub fn new(providers: Vec<MonoizeProvider>, advertised: &[String]) -> Self {
        Self(Arc::new(RwLock::new(MemoryRoutingState::new(
            providers, advertised,
        ))))
    }

    pub fn replace(&self, providers: Vec<MonoizeProvider>, advertised: &[String]) {
        let next = MemoryRoutingState::new(providers, advertised);
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn catalog(&self) -> Arc<RoutingCatalog> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .catalog
            .clone()
    }

    fn providers(&self) -> Vec<MonoizeProvider> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .providers
            .clone()
    }
}

pub struct Capabilities(RwLock<Arc<CapabilityCatalog>>);

impl Capabilities {
    pub fn new(rules: Vec<ModelCapabilityRule>, aliases: Vec<ModelAliasRule>) -> Self {
        Self(RwLock::new(Arc::new(CapabilityCatalog::with_overrides(
            rules, aliases,
        ))))
    }

    pub fn replace(&self, rules: Vec<ModelCapabilityRule>, aliases: Vec<ModelAliasRule>) {
        let next = Arc::new(CapabilityCatalog::with_overrides(rules, aliases));
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn catalog(&self) -> Arc<CapabilityCatalog> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait::async_trait]
impl crate::gateway::host::Routes for Routes {
    async fn catalog(&self) -> Result<Arc<RoutingCatalog>, String> {
        Ok(self.catalog())
    }

    async fn providers(&self) -> Result<Vec<MonoizeProvider>, String> {
        Ok(self.providers())
    }
}

#[async_trait::async_trait]
impl crate::gateway::host::Capabilities for Capabilities {
    async fn catalog(&self) -> Result<Arc<CapabilityCatalog>, String> {
        Ok(self.catalog())
    }
}
