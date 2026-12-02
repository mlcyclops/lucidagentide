# Lucid Meeting Hub capacity for one region on Google Cloud (contract SC-1 revision 6, SC-1f): the media and TURN
# regional managed instance groups the relay's capacity controller resizes, each node with its own public address from
# the pool's reserved addresses, the region's managed Redis (Memorystore, TLS), and the federated and node identities.
# See README.md.

locals {
  prefix = var.name_prefix != "" ? var.name_prefix : "lucid-${var.region}"

  # The bootstrap settings every node reads from /etc/lucid-bootstrap/env.json (no secret; the Memorystore server CA
  # is public).
  bootstrap = {
    region        = var.region
    relay         = var.relay_nodes_url
    script_url    = var.meet_linux_script_url
    script_sha256 = var.meet_linux_script_sha256
    node_domain   = var.node_domain
    tls_secret    = var.tls_secret_id
  }
}

resource "google_project_service" "apis" {
  for_each = var.create_shared ? toset([
    "compute.googleapis.com",
    "redis.googleapis.com",
    "iam.googleapis.com",
    "iamcredentials.googleapis.com",
    "sts.googleapis.com",
    "secretmanager.googleapis.com",
    "dns.googleapis.com",
  ]) : toset([])
  service            = each.value
  disable_on_destroy = false
}

# ---- network: the nodes have no external address until they take one of their pool's; Cloud NAT carries their
# bootstrap traffic, Private Google Access their Google API calls ----

resource "google_compute_network" "main" {
  name                    = "${local.prefix}-vpc"
  auto_create_subnetworks = false

  depends_on = [google_project_service.apis]
}

resource "google_compute_subnetwork" "nodes" {
  name                     = "${local.prefix}-nodes"
  region                   = var.gcp_region
  network                  = google_compute_network.main.id
  ip_cidr_range            = var.subnet_cidr
  private_ip_google_access = true
}

resource "google_compute_router" "main" {
  name    = "${local.prefix}-router"
  region  = var.gcp_region
  network = google_compute_network.main.id
}

resource "google_compute_router_nat" "main" {
  name                               = "${local.prefix}-nat"
  router                             = google_compute_router.main.name
  region                             = var.gcp_region
  nat_ip_allocate_option             = "AUTO_ONLY"
  source_subnetwork_ip_ranges_to_nat = "ALL_SUBNETWORKS_ALL_IP_RANGES"
}

# ---- firewall: exactly the SC-1b ports (ingress is denied otherwise); LiveKit's metrics (6789) stay on loopback ----

resource "google_compute_firewall" "media" {
  name          = "${local.prefix}-media"
  network       = google_compute_network.main.id
  direction     = "INGRESS"
  source_ranges = var.client_cidrs
  target_tags   = ["${local.prefix}-media"]

  allow {
    protocol = "tcp"
    ports    = ["7443", "7881"]
  }

  allow {
    protocol = "udp"
    ports    = ["50000-60000"]
  }
}

resource "google_compute_firewall" "turn" {
  name          = "${local.prefix}-turn"
  network       = google_compute_network.main.id
  direction     = "INGRESS"
  source_ranges = var.client_cidrs
  target_tags   = ["${local.prefix}-turn"]

  allow {
    protocol = "udp"
    ports    = ["3478", "49160-49260"]
  }

  allow {
    protocol = "tcp"
    ports    = ["3478", "5349"]
  }
}

# ---- the pools ----

module "media" {
  source = "./modules/pool"

  name             = "${local.prefix}-media"
  role             = "media"
  project          = var.project
  gcp_region       = var.gcp_region
  bootstrap        = merge(local.bootstrap, { redis_ca_pem = google_redis_instance.main.server_ca_certs[0].cert })
  bootstrap_script = file("${path.module}/node-bootstrap.sh")
  org_ca_pem       = var.org_ca_pem
  image            = var.image
  machine_type     = var.media_machine_type
  capacity         = var.media_capacity
  max_capacity     = var.media_max_capacity
  subnetwork       = google_compute_subnetwork.nodes.id
  service_account  = local.node_sa_email
  dns_managed_zone = var.dns_managed_zone
  node_domain      = var.node_domain
}

module "turn" {
  source = "./modules/pool"

  name             = "${local.prefix}-turn"
  role             = "turn"
  project          = var.project
  gcp_region       = var.gcp_region
  bootstrap        = local.bootstrap
  bootstrap_script = file("${path.module}/node-bootstrap.sh")
  org_ca_pem       = var.org_ca_pem
  image            = var.image
  machine_type     = var.turn_machine_type
  capacity         = var.turn_capacity
  max_capacity     = var.turn_max_capacity
  subnetwork       = google_compute_subnetwork.nodes.id
  service_account  = local.node_sa_email
  dns_managed_zone = var.dns_managed_zone
  node_domain      = var.node_domain
}
