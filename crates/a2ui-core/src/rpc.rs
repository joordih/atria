use std::collections::{BTreeMap, VecDeque};

use serde_json::{Map, Value};

use crate::error::{A2uiError, RpcErrorCode};
use crate::protocol::{
    CallAgentFunctionPayload, CallFunctionPayload, FunctionResponsePayload, RendererToAgentMessage,
};
use crate::snapshot::canonical_json;

mod args;
mod boundaries;
mod renderer_calls;

pub const MAX_REACTIVE_RPC_CACHE: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub enum OutboundOutcome {
    Pending,
    Resolved(Value),
    Failed { code: RpcErrorCode, message: String },
}

#[derive(Debug, Clone)]
struct PendingOutbound {
    surface_id: String,
    call: CallFunctionPayload,
    cache_key: Option<(String, String, String)>,
}

#[derive(Debug, Default)]
pub struct RpcState {
    disposed: bool,
    has_outbound_listener: bool,
    pending_outbound: BTreeMap<String, PendingOutbound>,
    settled_results: BTreeMap<String, Result<Value, (RpcErrorCode, String)>>,
    reactive_cache: BTreeMap<(String, String, String, String), Value>,
    reactive_order: VecDeque<(String, String, String, String)>,
    next_call_seq: u64,
    pub outbound_messages: Vec<RendererToAgentMessage>,
}

impl RpcState {
    #[must_use]
    pub fn new(has_outbound_listener: bool) -> Self {
        Self {
            has_outbound_listener,
            ..Self::default()
        }
    }

    pub fn set_outbound_listener(&mut self, attached: bool) {
        self.has_outbound_listener = attached;
    }

    #[must_use]
    pub const fn has_outbound_listener(&self) -> bool {
        self.has_outbound_listener
    }

    #[must_use]
    pub const fn is_disposed(&self) -> bool {
        self.disposed
    }

    pub fn next_function_call_id(&mut self) -> String {
        self.next_call_seq += 1;
        format!("rpc_call_{}", self.next_call_seq)
    }

    pub fn start_outbound_call(
        &mut self,
        surface_id: &str,
        function_call_id: Option<String>,
        call: CallFunctionPayload,
        reactive: bool,
    ) -> Result<String, A2uiError> {
        if self.disposed {
            return Err(A2uiError::Rpc {
                code: RpcErrorCode::Disposed,
                message: "RpcState has been disposed".to_string(),
                function_call_id,
            });
        }
        if !self.has_outbound_listener {
            return Err(A2uiError::Rpc {
                code: RpcErrorCode::NoListener,
                message: "No outbound listener attached for callAgentFunction".to_string(),
                function_call_id,
            });
        }
        let call_id = function_call_id.unwrap_or_else(|| self.next_function_call_id());
        if self.pending_outbound.contains_key(&call_id) {
            return Err(A2uiError::Rpc {
                code: RpcErrorCode::Duplicate,
                message: format!("Duplicate in-flight functionCallId '{call_id}'"),
                function_call_id: Some(call_id),
            });
        }

        let cat_id = call.catalog_id.clone().unwrap_or_default();
        let args_canon = canonical_json(&Value::Object(call.args.clone()));

        if reactive {
            let cache_key = (
                surface_id.to_string(),
                cat_id.clone(),
                call.call.clone(),
                args_canon.clone(),
            );
            if let Some(cached) = self.reactive_cache.get(&cache_key) {
                self.settled_results
                    .insert(call_id.clone(), Ok(cached.clone()));
                return Ok(call_id);
            }
            for (existing_id, pending) in &self.pending_outbound {
                if pending.surface_id == surface_id
                    && let Some((c, n, a)) = &pending.cache_key
                    && c == &cat_id
                    && n == &call.call
                    && a == &args_canon
                {
                    return Ok(existing_id.clone());
                }
            }
        }

        let envelope = RendererToAgentMessage::call_agent_function(CallAgentFunctionPayload {
            surface_id: surface_id.to_string(),
            function_call_id: call_id.clone(),
            call_function: call.clone(),
        });
        self.outbound_messages.push(envelope);
        self.pending_outbound.insert(
            call_id.clone(),
            PendingOutbound {
                surface_id: surface_id.to_string(),
                call,
                cache_key: reactive.then_some((cat_id, call_id.clone(), args_canon)),
            },
        );
        Ok(call_id)
    }

    pub fn handle_agent_function_response(&mut self, resp: &FunctionResponsePayload) -> bool {
        if self.disposed {
            return false;
        }
        let Some(pending) = self.pending_outbound.remove(&resp.function_call_id) else {
            return false;
        };
        if let Some(err) = &resp.error {
            let code = match err.code.as_str() {
                "INVALID_FUNCTION_CALL" => RpcErrorCode::InvalidFunctionCall,
                "TIMEOUT" => RpcErrorCode::Timeout,
                "CANCELLED" => RpcErrorCode::Cancelled,
                "DISPOSED" => RpcErrorCode::Disposed,
                _ => RpcErrorCode::ExecutionError,
            };
            self.settled_results.insert(
                resp.function_call_id.clone(),
                Err((code, err.message.clone())),
            );
            return true;
        }
        let val = resp.value.clone().unwrap_or(Value::Null);
        if pending.cache_key.is_some() {
            let cat_id = pending.call.catalog_id.unwrap_or_default();
            let args_canon = canonical_json(&Value::Object(pending.call.args));
            let key = (pending.surface_id, cat_id, pending.call.call, args_canon);
            if self.reactive_cache.len() >= MAX_REACTIVE_RPC_CACHE
                && let Some(oldest) = self.reactive_order.pop_front()
            {
                self.reactive_cache.remove(&oldest);
            }
            self.reactive_order.push_back(key.clone());
            self.reactive_cache.insert(key, val.clone());
        }
        self.settled_results
            .insert(resp.function_call_id.clone(), Ok(val));
        true
    }

    #[must_use]
    pub fn outcome(&self, function_call_id: &str) -> OutboundOutcome {
        if let Some(res) = self.settled_results.get(function_call_id) {
            match res {
                Ok(v) => OutboundOutcome::Resolved(v.clone()),
                Err((code, msg)) => OutboundOutcome::Failed {
                    code: *code,
                    message: msg.clone(),
                },
            }
        } else if self.pending_outbound.contains_key(function_call_id) {
            OutboundOutcome::Pending
        } else {
            OutboundOutcome::Failed {
                code: RpcErrorCode::Cancelled,
                message: "Call not found or cancelled".to_string(),
            }
        }
    }

    #[must_use]
    pub fn cached_reactive_value(
        &self,
        surface_id: &str,
        catalog_id: &str,
        fn_name: &str,
        args: &Map<String, Value>,
    ) -> Option<&Value> {
        let args_canon = canonical_json(&Value::Object(args.clone()));
        self.reactive_cache.get(&(
            surface_id.to_string(),
            catalog_id.to_string(),
            fn_name.to_string(),
            args_canon,
        ))
    }

    pub fn cancel_surface_calls(&mut self, surface_id: &str) -> Vec<String> {
        let ids: Vec<String> = self
            .pending_outbound
            .iter()
            .filter(|(_, p)| p.surface_id == surface_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.pending_outbound.remove(id);
            self.settled_results.insert(
                id.clone(),
                Err((
                    RpcErrorCode::Cancelled,
                    format!("Surface '{surface_id}' calls cancelled"),
                )),
            );
        }
        self.reactive_cache
            .retain(|(sid, _, _, _), _| sid != surface_id);
        self.reactive_order
            .retain(|(sid, _, _, _)| sid != surface_id);
        ids
    }

    pub fn timeout_call(&mut self, function_call_id: &str) -> bool {
        if self.pending_outbound.remove(function_call_id).is_some() {
            self.settled_results.insert(
                function_call_id.to_string(),
                Err((
                    RpcErrorCode::Timeout,
                    format!("Outbound call '{function_call_id}' timed out"),
                )),
            );
            true
        } else {
            false
        }
    }

    pub fn dispose(&mut self) -> Vec<String> {
        self.disposed = true;
        let ids: Vec<String> = self.pending_outbound.keys().cloned().collect();
        for id in &ids {
            self.pending_outbound.remove(id);
            self.settled_results.insert(
                id.clone(),
                Err((
                    RpcErrorCode::Cancelled,
                    "RpcState disposed while call was in-flight".to_string(),
                )),
            );
        }
        self.reactive_cache.clear();
        self.reactive_order.clear();
        ids
    }

    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending_outbound.len()
    }

    pub fn drain_outbound(&mut self) -> Vec<RendererToAgentMessage> {
        std::mem::take(&mut self.outbound_messages)
    }
}
