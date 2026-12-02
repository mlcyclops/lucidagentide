# The relay's federated identity (P4: no key file) and the nodes' service account, each with only what it calls.
# The pool, its provider, both service accounts and both custom roles are project-wide (relay.json names one audience
# and one service account); every region adds its own bindings, conditioned on its own groups, instances and
# addresses.

data "google_project" "current" {
  project_id = var.project
}

locals {
  capacity_sa_email = "${var.capacity_service_account}@${var.project}.iam.gserviceaccount.com"
  node_sa_email     = var.create_shared ? google_service_account.node[0].email : "${var.node_service_account}@${var.project}.iam.gserviceaccount.com"
  pool_name         = "projects/${data.google_project.current.number}/locations/global/workloadIdentityPools/${var.wif_pool_id}"
  capacity_role     = var.create_shared ? google_project_iam_custom_role.capacity[0].id : "projects/${var.project}/roles/lucidMeetCapacity"
  node_role         = var.create_shared ? google_project_iam_custom_role.node[0].id : "projects/${var.project}/roles/lucidMeetNode"
  node_list_role    = var.create_shared ? google_project_iam_custom_role.node_list[0].id : "projects/${var.project}/roles/lucidMeetNodeList"
  groups = [
    "projects/${var.project}/regions/${var.gcp_region}/instanceGroupManagers/${local.prefix}-media",
    "projects/${var.project}/regions/${var.gcp_region}/instanceGroupManagers/${local.prefix}-turn",
  ]
  # This region's instances: a zone of the region and a name of one of its groups.
  instances = "(resource.name.startsWith(\"projects/${var.project}/zones/${var.gcp_region}-\") && resource.name.extract(\"/instances/{name}\").startsWith(\"${local.prefix}-\"))"
}

# ---- the relay's identity: workload identity federation from the organization's OIDC issuer ----

resource "google_iam_workload_identity_pool" "relay" {
  count                     = var.create_shared ? 1 : 0
  workload_identity_pool_id = var.wif_pool_id
  display_name              = "Lucid relay"
  description               = "The Lucid relay's OIDC issuer (capacity controller)"

  depends_on = [google_project_service.apis]
}

resource "google_iam_workload_identity_pool_provider" "relay" {
  count                              = var.create_shared ? 1 : 0
  workload_identity_pool_id          = google_iam_workload_identity_pool.relay[0].workload_identity_pool_id
  workload_identity_pool_provider_id = var.wif_provider_id
  display_name                       = "Lucid relay issuer"
  attribute_mapping                  = { "google.subject" = "assertion.sub" }
  attribute_condition                = "assertion.sub == \"${var.federation_subject}\""

  oidc {
    issuer_uri        = var.federation_issuer_url
    allowed_audiences = var.federation_audiences
  }
}

resource "google_service_account" "capacity" {
  count        = var.create_shared ? 1 : 0
  account_id   = var.capacity_service_account
  display_name = "Lucid Meeting Hub capacity controller"
  description  = "Impersonated by the relay through workload identity federation; no key"

  depends_on = [google_project_service.apis]
}

# Only the issuer's subject may impersonate it.
resource "google_service_account_iam_member" "capacity_federation" {
  count              = var.create_shared ? 1 : 0
  service_account_id = google_service_account.capacity[0].name
  role               = "roles/iam.workloadIdentityUser"
  member             = "principal://iam.googleapis.com/${local.pool_name}/subject/${var.federation_subject}"
}

resource "google_project_iam_custom_role" "capacity" {
  count       = var.create_shared ? 1 : 0
  role_id     = "lucidMeetCapacity"
  title       = "Lucid capacity controller"
  description = "Resize and delete instances of the Lucid managed instance groups, list their members, read instances"
  permissions = [
    "compute.instanceGroupManagers.get",
    "compute.instanceGroupManagers.update",
    "compute.instances.get",
  ]
}

resource "google_project_iam_member" "capacity" {
  project = var.project
  role    = local.capacity_role
  member  = "serviceAccount:${local.capacity_sa_email}"

  condition {
    title       = "${local.prefix} groups and instances"
    description = "The region's media and TURN groups and their instances"
    expression  = "resource.name == \"${local.groups[0]}\" || resource.name == \"${local.groups[1]}\" || ${local.instances}"
  }

  depends_on = [google_service_account.capacity]
}

# ---- the nodes' identity ----

resource "google_service_account" "node" {
  count        = var.create_shared ? 1 : 0
  account_id   = var.node_service_account
  display_name = "Lucid Meeting Hub media and TURN nodes"
  description  = "Their identity tokens prove the attested join; they take a pool address and read their certificate"

  depends_on = [google_project_service.apis]
}

resource "google_project_iam_custom_role" "node" {
  count       = var.create_shared ? 1 : 0
  role_id     = "lucidMeetNode"
  title       = "Lucid node address"
  description = "Take a reserved address of the node's pool"
  permissions = [
    "compute.addresses.get",
    "compute.addresses.use",
    "compute.instances.addAccessConfig",
    "compute.instances.get",
    "compute.subnetworks.useExternalIp",
    "compute.zoneOperations.get",
  ]
}

resource "google_project_iam_custom_role" "node_list" {
  count       = var.create_shared ? 1 : 0
  role_id     = "lucidMeetNodeList"
  title       = "Lucid node address list"
  description = "List the region's reserved addresses (a list cannot be conditioned on a name)"
  permissions = ["compute.addresses.list"]
}

resource "google_project_iam_member" "node" {
  project = var.project
  role    = local.node_role
  member  = "serviceAccount:${local.node_sa_email}"

  condition {
    title       = "${local.prefix} node addresses"
    description = "The region's pool addresses, its subnet, its instances and their operations"
    expression  = "resource.name.startsWith(\"projects/${var.project}/regions/${var.gcp_region}/addresses/${local.prefix}-\") || resource.name == \"projects/${var.project}/regions/${var.gcp_region}/subnetworks/${local.prefix}-nodes\" || ${local.instances} || (resource.name.startsWith(\"projects/${var.project}/zones/${var.gcp_region}-\") && resource.name.extract(\"/operations/{op}\") != \"\")"
  }
}

resource "google_project_iam_member" "node_list" {
  count   = var.create_shared ? 1 : 0
  project = var.project
  role    = local.node_list_role
  member  = "serviceAccount:${local.node_sa_email}"
}

resource "google_secret_manager_secret_iam_member" "node_certificate" {
  project   = var.project
  secret_id = var.tls_secret_id
  role      = "roles/secretmanager.secretAccessor"
  member    = "serviceAccount:${local.node_sa_email}"
}
