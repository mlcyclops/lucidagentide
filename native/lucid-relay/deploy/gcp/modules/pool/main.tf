# One pool (media or TURN) of a region: its reserved external addresses (every address the pool can ever use, so
# their DNS records are made once and never dangle), the instance template (no external address of its own, the node
# service account, Shielded VM, cloud-init running the bootstrap) and the regional managed instance group the capacity
# controller resizes.

terraform {
  required_providers {
    google = {
      source = "hashicorp/google"
    }
  }
}

locals {
  cloud_init = join("\n", [
    "#cloud-config",
    "package_update: true",
    "packages:",
    "  - jq",
    "  - curl",
    "  - openssl",
    "write_files:",
    "  - path: /etc/lucid-bootstrap/env.json",
    "    permissions: '0600'",
    "    encoding: b64",
    "    content: ${base64encode(jsonencode(merge(var.bootstrap, { role = var.role, pool = var.name })))}",
    "  - path: /etc/lucid-bootstrap/ca.crt",
    "    permissions: '0644'",
    "    encoding: b64",
    "    content: ${base64encode(var.org_ca_pem)}",
    "  - path: /usr/local/sbin/lucid-node-bootstrap",
    "    permissions: '0755'",
    "    encoding: b64",
    "    content: ${base64encode(var.bootstrap_script)}",
    "runcmd:",
    "  - [/bin/bash, -c, \"/usr/local/sbin/lucid-node-bootstrap >>/var/log/lucid-node-bootstrap.log 2>&1\"]",
    "",
  ])
}

resource "google_compute_address" "pool" {
  count        = var.max_capacity
  name         = "${var.name}-${count.index}"
  region       = var.gcp_region
  address_type = "EXTERNAL"
  network_tier = "PREMIUM"
  labels       = { "lucid-pool" = var.name }
}

resource "google_dns_record_set" "pool" {
  count        = var.dns_managed_zone != "" ? var.max_capacity : 0
  managed_zone = var.dns_managed_zone
  name         = "ip-${replace(google_compute_address.pool[count.index].address, ".", "-")}.${var.node_domain}."
  type         = "A"
  ttl          = 300
  rrdatas      = [google_compute_address.pool[count.index].address]
}

resource "google_compute_instance_template" "pool" {
  name_prefix  = "${var.name}-"
  machine_type = var.machine_type
  region       = var.gcp_region
  tags         = [var.name]
  labels       = { "lucid-pool" = var.name }

  disk {
    source_image = var.image
    boot         = true
    auto_delete  = true
    disk_size_gb = 30
    disk_type    = "pd-balanced"
  }

  # No access config: the node takes one of the pool's addresses at its first boot.
  network_interface {
    subnetwork = var.subnetwork
  }

  service_account {
    email  = var.service_account
    scopes = ["cloud-platform"]
  }

  shielded_instance_config {
    enable_secure_boot          = true
    enable_vtpm                 = true
    enable_integrity_monitoring = true
  }

  metadata = {
    "user-data"              = local.cloud_init
    "enable-oslogin"         = "TRUE"
    "block-project-ssh-keys" = "TRUE"
  }

  lifecycle {
    create_before_destroy = true
  }
}

resource "google_compute_region_instance_group_manager" "pool" {
  name               = var.name
  region             = var.gcp_region
  base_instance_name = var.name
  target_size        = var.capacity

  version {
    instance_template = google_compute_instance_template.pool.id
  }

  # A new template reaches new instances only; nothing is moved between zones (a node leaves only through the
  # controller's drain).
  update_policy {
    type                         = "OPPORTUNISTIC"
    minimal_action               = "REPLACE"
    instance_redistribution_type = "NONE"
    max_surge_fixed              = 0
    max_unavailable_fixed        = 3
  }

  # The capacity controller owns the count after the first deployment.
  lifecycle {
    ignore_changes = [target_size]
  }
}
