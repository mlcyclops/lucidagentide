output "audience" {
  description = "relay.json gcp.audience"
  value       = "//iam.googleapis.com/${local.pool_name}/providers/${var.wif_provider_id}"
}

output "capacity_service_account" {
  description = "relay.json gcp.service_account"
  value       = local.capacity_sa_email
}

output "policy_provider" {
  description = "The capacity policy's regions.<region>.provider for this region"
  value = {
    kind    = "gcp"
    project = var.project
    region  = var.gcp_region
    instance_groups = {
      media = module.media.group
      turn  = module.turn.group
    }
  }
}

output "redis_address" {
  description = "relay.json media_pools.<region>.address (with \"tls\": true)"
  value       = "${google_redis_instance.main.host}:${google_redis_instance.main.port}"
}

output "redis_name" {
  description = "gcloud redis instances get-auth-string <redis_name> --region <gcp_region>, for the relay's password_file"
  value       = google_redis_instance.main.name
}

output "media_addresses" {
  description = "The media pool's reserved addresses: one DNS A record ip-<a>-<b>-<c>-<d>.<node_domain> each"
  value       = module.media.addresses
}

output "turn_addresses" {
  description = "The TURN pool's reserved addresses: one DNS A record each"
  value       = module.turn.addresses
}
