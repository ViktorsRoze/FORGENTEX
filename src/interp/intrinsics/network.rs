//! Built-in functions: the network and sockets, behind the effects that grant them.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_network_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        match name {
            "core_socket_tcp_request" => {
                expect_arity(name, args, 2)?;
                let endpoint = self.eval_expr(&args[0], env)?.as_str_value()?;
                let payload = self.eval_expr(&args[1], env)?.as_str_value()?;
                let net = self.require_net()?;
                Ok(Some(Value::String(
                    net.tcp_request(&endpoint, &payload)?.into(),
                )))
            }
            "core_socket_tcp_send" => {
                expect_arity(name, args, 2)?;
                let endpoint = self.eval_expr(&args[0], env)?.as_str_value()?;
                let payload = self.eval_expr(&args[1], env)?.as_str_value()?;
                let net = self.require_net()?;
                Ok(Some(Value::Int(net.tcp_send(&endpoint, &payload)? as i64)))
            }
            "core_net_http_get" | "core_runtime_net_http_get" => {
                expect_arity(name, args, 2)?;
                let scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let url = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(ok_string(format!("pong:{scope}:{url}"))))
            }
            "core_net_http_post" | "core_runtime_net_http_post" => {
                expect_arity(name, args, 3)?;
                let scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let url = self.eval_expr(&args[1], env)?.as_str_value()?;
                let body = self.eval_expr(&args[2], env)?.as_str_value()?;
                Ok(Some(ok_string(format!(
                    "accepted:{scope}:{url}:{}",
                    body.len()
                ))))
            }
            "core_net_tcp_send"
            | "core_runtime_net_tcp_send"
            | "core_net_udp_send"
            | "core_runtime_net_udp_send"
            | "core_net_websocket_send"
            | "core_runtime_net_websocket_send" => {
                expect_arity(name, args, 3)?;
                let _scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let _endpoint = self.eval_expr(&args[1], env)?.as_str_value()?;
                let payload = self.eval_expr(&args[2], env)?.as_str_value()?;
                Ok(Some(ok_usize(payload.len())))
            }
            _ => Ok(None),
        }
    }
}
