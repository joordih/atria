use std::collections::BTreeSet;

use a2ui_core::ResolvedNode;

use super::A2uiRuntime;

impl A2uiRuntime {
    #[must_use]
    pub fn identity_for(&self, surface_id: &str, instance_id: &str) -> u64 {
        self.view_identities
            .get(&(surface_id.to_string(), instance_id.to_string()))
            .map_or(0, |(id, _)| *id)
    }

    pub(super) fn refresh_identities_for_surface(&mut self, surface_id: &str) {
        let Some(root) = self.processor.resolve_surface(surface_id) else {
            return;
        };
        let mut live_keys = BTreeSet::new();
        self.collect_live_identity_keys(surface_id, &root, &mut live_keys);
        self.view_identities
            .retain(|(sid, key), _| sid != surface_id || live_keys.contains(key));
    }

    fn collect_live_identity_keys(
        &mut self,
        surface_id: &str,
        node: &ResolvedNode,
        live_keys: &mut BTreeSet<String>,
    ) {
        let key = node.instance_id.clone();
        live_keys.insert(key.clone());
        let map_key = (surface_id.to_string(), key.clone());
        let is_new_or_retyped = match self.view_identities.get(&map_key) {
            Some((_, prev_ty)) => *prev_ty != node.component_type,
            None => true,
        };
        if is_new_or_retyped {
            let id = self.next_identity;
            self.next_identity = self.next_identity.saturating_add(1);
            self.view_identities
                .insert(map_key.clone(), (id, node.component_type.clone()));
            self.cache.forget_node_widgets(&map_key);
        }
        for child in &node.children {
            self.collect_live_identity_keys(surface_id, child, live_keys);
        }
        for slot in node.named_slots.values() {
            self.collect_live_identity_keys(surface_id, slot, live_keys);
        }
    }
}
