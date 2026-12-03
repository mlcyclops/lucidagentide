# The region's managed Redis for LiveKit (P26): Memorystore for Redis, Standard tier (a replica in another zone with
# automatic failover), TLS (server authentication, port 6378) and AUTH, reachable from the VPC only. Its server CA is
# Google's own per instance: the media nodes add it to their trust store (node-bootstrap.sh). The AUTH string is read
# with gcloud for the relay's password_file, never an output; it is in the Terraform state too, so keep the state in an
# encrypted backend.

resource "google_redis_instance" "main" {
  name                    = "${local.prefix}-redis"
  display_name            = "Lucid Meeting Hub ${var.region} LiveKit cluster"
  region                  = var.gcp_region
  tier                    = "STANDARD_HA"
  memory_size_gb          = var.redis_memory_size_gb
  redis_version           = "REDIS_7_2"
  authorized_network      = google_compute_network.main.id
  auth_enabled            = true
  transit_encryption_mode = "SERVER_AUTHENTICATION"

  depends_on = [google_project_service.apis]
}
