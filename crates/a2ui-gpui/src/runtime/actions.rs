use a2ui_core::{DataContext, DispatchActionOptions, RendererToAgentMessage};
use gpui_kit::Context;
use jiff::Timestamp;
use serde_json::Value;

use super::scan::{ErrorEnvelope, collect_matching_modals, find_nested_agent_function_call};
use super::{A2uiRuntime, ActionTrigger, RuntimeEvent};

impl A2uiRuntime {
    pub fn dispatch_action_with_activation(
        &mut self,
        surface_id: &str,
        component_id: &str,
        action: &Value,
        data_context: &DataContext,
        trigger: ActionTrigger,
        cx: &mut Context<Self>,
    ) {
        let ActionTrigger {
            template_index,
            user_activated,
        } = trigger;
        if user_activated {
            self.open_modals_for_trigger(surface_id, component_id);
        }
        let surface_cat = self.surface_catalog_id(surface_id);
        let effective_action = if let Some(nested_call) = find_nested_agent_function_call(
            action,
            surface_cat.as_deref(),
            self.processor.catalogs(),
            self.processor.functions(),
        ) {
            serde_json::json!({ "functionCall": nested_call })
        } else {
            action.clone()
        };

        let now = Timestamp::now().to_string();
        match self.processor.dispatch_action(
            surface_id,
            component_id,
            &effective_action,
            data_context,
            DispatchActionOptions {
                template_index,
                user_activated,
                timestamp: &now,
                metadata: None,
            },
        ) {
            Ok(maybe_msg) => {
                let drained = self.processor.drain_outbound_messages();
                let msgs: Vec<RendererToAgentMessage> = if drained.is_empty() {
                    maybe_msg.into_iter().collect()
                } else {
                    drained
                };
                for m in &msgs {
                    if let RendererToAgentMessage::CallAgentFunction {
                        call_agent_function,
                        ..
                    } = m
                    {
                        self.pending_action_calls.insert(
                            call_agent_function.function_call_id.clone(),
                            call_agent_function.surface_id.clone(),
                        );
                    }
                }
                if !msgs.is_empty() {
                    cx.emit(RuntimeEvent::OutboundMessages(msgs));
                }
                cx.emit(RuntimeEvent::SurfaceUpdated(surface_id.to_string()));
            }
            Err(err) => {
                let drained = self.processor.drain_outbound_messages();
                if drained.is_empty() {
                    let s = err.to_structured();
                    let error_msg = ErrorEnvelope {
                        code: s.code,
                        message: s.message,
                        surface_id: surface_id.to_string(),
                        function_call_id: s.function_call_id,
                        path: s.path,
                    }
                    .into();
                    cx.emit(RuntimeEvent::OutboundMessages(vec![error_msg]));
                } else {
                    cx.emit(RuntimeEvent::OutboundMessages(drained));
                }
            }
        }
        cx.notify();
    }

    pub fn dispatch_action(
        &mut self,
        surface_id: &str,
        component_id: &str,
        action: &Value,
        data_context: &DataContext,
        template_index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_action_with_activation(
            surface_id,
            component_id,
            action,
            data_context,
            ActionTrigger {
                template_index,
                user_activated: true,
            },
            cx,
        );
    }

    fn open_modals_for_trigger(&mut self, surface_id: &str, trigger_component_id: &str) {
        let Some(root) = self.processor.resolve_surface(surface_id) else {
            return;
        };
        let mut to_open = Vec::new();
        collect_matching_modals(&root, trigger_component_id, &mut to_open);
        for inst_id in to_open {
            self.cache
                .open_modals
                .insert((surface_id.to_string(), inst_id), true);
        }
    }
}
