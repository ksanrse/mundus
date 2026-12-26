//! One isolated QuickJS VM per connector.
//!
//! Each [`ConnectorVm`] owns its own QuickJS `Runtime` + `Context`: a
//! memory limit, an execution-timeout interrupt handler, no broad stdlib
//! globals (no `fetch`/`process`/`require`/`std`/`os`/… — QuickJS core
//! only), and no state shared with any other VM. The only host capability
//! inside the VM is the `mundus` SDK global installed by
//! [`ConnectorVm::install_sdk`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rquickjs::{CatchResultExt, Context, Ctx, FromJs, Function, IntoJs, Runtime};

use crate::error::ConnectorError;
use crate::host::HostOps;
use crate::sdk::{dispatch_sdk_call, SDK_PRELUDE};

/// Execution limits applied to one connector VM.
#[derive(Clone, Copy, Debug)]
pub struct VmLimits {
    /// Hard memory ceiling for the VM's QuickJS runtime, in bytes.
    pub memory_limit_bytes: usize,
    /// Wall-clock budget for one evaluation; exceeded runs are interrupted.
    pub execution_timeout: Duration,
}

/// SDK exposure options for [`ConnectorVm::install_sdk_with_options`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SdkOptions {
    /// Expose `mundus.import.stage` in the JS prelude. Import-session VMs
    /// only: one-shot runs leave `mundus.import` undefined so entries fall
    /// back to the legacy direct `mundus.objects.upsert`.
    pub expose_import_stage: bool,
}

impl Default for VmLimits {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 16 * 1024 * 1024,
            execution_timeout: Duration::from_secs(5),
        }
    }
}

/// An isolated QuickJS VM for one connector.
///
/// Not `Send`: a VM is confined to the thread that runs the connector,
/// which is also what keeps the host-call bridge simple.
pub struct ConnectorVm {
    context: Context,
    deadline_ms: Arc<AtomicU64>,
    limits: VmLimits,
}

impl ConnectorVm {
    /// Create a VM with its own runtime, memory limit and interrupt handler.
    pub fn new(limits: VmLimits) -> Result<Self, ConnectorError> {
        let runtime = Runtime::new()
            .map_err(|error| ConnectorError::Vm(format!("quickjs runtime: {error}")))?;
        runtime.set_memory_limit(limits.memory_limit_bytes);
        let deadline_ms = Arc::new(AtomicU64::new(0));
        let handler_deadline = Arc::clone(&deadline_ms);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let deadline = handler_deadline.load(Ordering::Relaxed);
            deadline != 0 && now_ms() >= deadline
        })));
        // The context keeps the runtime alive through its own Arc; the
        // runtime handle itself is not needed after construction.
        let context = Context::full(&runtime)
            .map_err(|error| ConnectorError::Vm(format!("quickjs context: {error}")))?;
        Ok(Self {
            context,
            deadline_ms,
            limits,
        })
    }

    /// The limits this VM was created with.
    pub fn limits(&self) -> VmLimits {
        self.limits
    }

    /// Install the `mundus` SDK global backed by `host`, gated by the
    /// connector's declared `permissions`, with default exposure (no import
    /// staging — the one-shot run shape).
    pub fn install_sdk(
        &self,
        host: Arc<dyn HostOps>,
        connector_id: &str,
        permissions: &[String],
    ) -> Result<(), ConnectorError> {
        self.install_sdk_with_options(host, connector_id, permissions, SdkOptions::default())
    }

    /// Install the `mundus` SDK global backed by `host`, gated by the
    /// connector's declared `permissions`, with explicit exposure options.
    /// [`SdkOptions::expose_import_stage`] adds `mundus.import.stage` to the
    /// prelude — import-session VMs only.
    pub fn install_sdk_with_options(
        &self,
        host: Arc<dyn HostOps>,
        connector_id: &str,
        permissions: &[String],
        options: SdkOptions,
    ) -> Result<(), ConnectorError> {
        let connector_id = connector_id.to_owned();
        let permissions = permissions.to_vec();
        self.context.with(|ctx| {
            let dispatch = Function::new(
                ctx.clone(),
                move |ctx: Ctx<'_>,
                      operation: String,
                      params_json: String|
                      -> rquickjs::Result<String> {
                    match dispatch_sdk_call(
                        host.as_ref(),
                        &connector_id,
                        &permissions,
                        &operation,
                        &params_json,
                    ) {
                        Ok(json) => Ok(json),
                        Err(message) => Err(ctx.throw(message.into_js(&ctx)?)),
                    }
                },
            )
            .map_err(|error| ConnectorError::Vm(format!("sdk dispatch function: {error}")))?;
            ctx.globals()
                .set("__mundusDispatch", dispatch.into_value())
                .map_err(|error| ConnectorError::Vm(format!("sdk global: {error}")))?;
            if options.expose_import_stage {
                // Consumed and deleted by the prelude; one-shot runs never
                // set it, so `mundus.import` stays undefined there.
                ctx.globals()
                    .set("__mundusExposeImportStage", true)
                    .map_err(|error| ConnectorError::Vm(format!("sdk stage flag: {error}")))?;
            }
            ctx.eval::<(), _>(SDK_PRELUDE)
                .catch(&ctx)
                .map_err(|error| ConnectorError::Vm(format!("sdk prelude: {error}")))?;
            Ok(())
        })
    }

    /// Evaluate `script` in the VM under the execution timeout.
    pub fn eval<T>(&self, script: &str) -> Result<T, ConnectorError>
    where
        T: for<'js> FromJs<'js>,
    {
        self.arm_deadline();
        let result = self.context.with(|ctx| {
            ctx.eval::<T, _>(script)
                .catch(&ctx)
                .map_err(|error| ConnectorError::Js(error.to_string()))
        });
        self.disarm_deadline();
        result
    }

    /// Evaluate a connector entry script and call its `main(input)`,
    /// returning the JSON-serialized result. `input` is passed to `main` as
    /// a parsed JSON value (`undefined` when `None`).
    ///
    /// The entry script must define a global `main` function; a throw, a
    /// timeout interrupt or a memory-limit abort all surface as
    /// [`ConnectorError::Js`]. One armed timeout window covers the eval and
    /// the call, exactly as before. For persisted multi-call sessions
    /// (streaming imports) use [`ConnectorVm::load_entry`] once and then
    /// [`ConnectorVm::call_main`] per window instead.
    pub fn run_connector(
        &self,
        entry_source: &str,
        input: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, ConnectorError> {
        self.arm_deadline();
        let result = self
            .eval_entry(entry_source)
            .and_then(|()| self.invoke_main(input));
        self.disarm_deadline();
        result
    }

    /// Evaluate an entry script once, defining its global `main` and any
    /// entry globals, without calling it. Pair with [`ConnectorVm::call_main`]
    /// for persisted multi-call sessions (streaming imports): VM globals —
    /// including the entry's parse state — survive between `call_main`
    /// invocations on the same VM. Each method call is separately subject to
    /// the execution timeout.
    pub fn load_entry(&self, entry_source: &str) -> Result<(), ConnectorError> {
        self.arm_deadline();
        let result = self.eval_entry(entry_source);
        self.disarm_deadline();
        result
    }

    /// Call the loaded entry's `main(input)` WITHOUT re-evaluating the entry
    /// source, so VM globals persist across calls — one persisted VM per
    /// import session, one call per stream window. `input` is passed as a
    /// parsed JSON value (`undefined` when `None`); the result is the
    /// JSON-serialized return value. A throw, timeout interrupt or
    /// memory-limit abort surfaces as [`ConnectorError::Js`].
    pub fn call_main(
        &self,
        input: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, ConnectorError> {
        self.arm_deadline();
        let result = self.invoke_main(input);
        self.disarm_deadline();
        result
    }

    fn eval_entry(&self, entry_source: &str) -> Result<(), ConnectorError> {
        self.context.with(|ctx| {
            ctx.eval::<(), _>(entry_source)
                .catch(&ctx)
                .map_err(|error| ConnectorError::Js(error.to_string()))
        })
    }

    fn invoke_main(
        &self,
        input: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, ConnectorError> {
        let result = self.context.with(|ctx| {
            let input_value = match input {
                Some(value) => {
                    let json = serde_json::to_string(value).map_err(|error| {
                        ConnectorError::Js(format!("input is not JSON: {error}"))
                    })?;
                    ctx.json_parse(json)
                        .catch(&ctx)
                        .map_err(|error| ConnectorError::Js(error.to_string()))?
                }
                None => rquickjs::Value::new_undefined(ctx.clone()),
            };
            ctx.globals()
                .set("__mundusInput", input_value)
                .map_err(|error| ConnectorError::Js(error.to_string()))?;
            let json = ctx
                .eval::<rquickjs::String, _>(CALL_MAIN_SCRIPT)
                .catch(&ctx)
                .map_err(|error| ConnectorError::Js(error.to_string()))?;
            let text = json
                .to_string()
                .map_err(|error| ConnectorError::Js(error.to_string()));
            let _ = ctx.globals().remove("__mundusInput");
            text
        });
        let json = result?;
        serde_json::from_str(&json)
            .map_err(|error| ConnectorError::Js(format!("main() result is not JSON: {error}")))
    }

    fn arm_deadline(&self) {
        let timeout_ms = self.limits.execution_timeout.as_millis() as u64;
        self.deadline_ms
            .store(now_ms().saturating_add(timeout_ms), Ordering::Relaxed);
    }

    fn disarm_deadline(&self) {
        self.deadline_ms.store(0, Ordering::Relaxed);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since_epoch| since_epoch.as_millis() as u64)
        .unwrap_or(0)
}

/// The script that invokes the entry's `main` with the input global and
/// JSON-serializes the result.
const CALL_MAIN_SCRIPT: &str = "JSON.stringify(globalThis.main(globalThis.__mundusInput))";
