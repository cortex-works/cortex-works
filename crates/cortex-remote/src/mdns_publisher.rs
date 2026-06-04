//! mDNS service publishing for fleet node auto-discovery.
//!
//! On startup, cortex-remote broadcasts itself as `_cortex-remote._tcp.local.`
//! so that cortex-studio can discover nodes without manual configuration.

use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Handle to the registered mDNS service; holds it as long as discovery is active.
pub struct MdnsPublisher {
    _daemon: Arc<Mutex<ServiceDaemon>>,
    service_name: String,
}

impl MdnsPublisher {
    /// Publish the cortex-remote node on mDNS.
    ///
    /// # Arguments
    /// - `addr`: The address to bind to (e.g., "0.0.0.0:47475" or "127.0.0.1:9090")
    /// - `hostname`: The node hostname (e.g., "my-machine.local")
    pub async fn publish(
        addr: &str,
        hostname: &str,
        os: Option<&str>,
        arch: Option<&str>,
        version: Option<&str>,
        username: Option<&str>,
    ) -> anyhow::Result<Self> {
        // Parse address to get port
        let (bind_host, port_str) = addr.rsplit_once(':').unwrap_or(("0.0.0.0", "47475"));
        let port: u16 = port_str.parse().unwrap_or(47475);

        // Use the bind host if it's not 0.0.0.0, otherwise default to localhost
        // (mDNS bridge will handle local address resolution)
        let broadcast_ip = if bind_host == "0.0.0.0" || bind_host == "::" {
            "127.0.0.1"
        } else {
            bind_host
        };

        // Build service name: "cortex-node-{hostname}"
        let short_hostname = hostname.split('.').next().unwrap_or(hostname);
        let service_name = format!("cortex-node-{short_hostname}");

        // Build service properties
        let mut properties = std::collections::HashMap::new();
        if let Some(os_name) = os {
            properties.insert("os".to_string(), os_name.to_string());
        }
        if let Some(arch_name) = arch {
            properties.insert("arch".to_string(), arch_name.to_string());
        }
        if let Some(ver) = version {
            properties.insert("version".to_string(), ver.to_string());
        }
        if let Some(user) = username {
            properties.insert("user".to_string(), user.to_string());
        }
        // Always include the hostname for easy identification
        properties.insert("hostname".to_string(), hostname.to_string());

        // Create ServiceInfo for mDNS broadcast
        let service_info = ServiceInfo::new(
            "_cortex-remote._tcp.local.",
            &service_name,
            hostname,
            broadcast_ip
                .parse::<IpAddr>()
                .unwrap_or("127.0.0.1".parse().unwrap()),
            port,
            Some(properties),
        )?;

        // Start mDNS daemon and register the service
        let daemon = ServiceDaemon::new()
            .map_err(|e| anyhow::anyhow!("failed to create mDNS daemon: {e}"))?;

        daemon
            .register(service_info)
            .map_err(|e| anyhow::anyhow!("failed to register mDNS service: {e}"))?;

        tracing::info!(
            service = service_name,
            hostname,
            port,
            ip = broadcast_ip,
            "cortex-remote published on mDNS as _{}_._cortex-remote._tcp.local.",
            service_name
        );

        Ok(MdnsPublisher {
            _daemon: Arc::new(Mutex::new(daemon)),
            service_name,
        })
    }
}

impl Drop for MdnsPublisher {
    fn drop(&mut self) {
        tracing::debug!(
            service = self.service_name,
            "mDNS service unregistered on shutdown"
        );
    }
}
