output "group" {
  description = "The group as the capacity policy names it."
  value       = "projects/${var.project}/regions/${var.gcp_region}/instanceGroupManagers/${google_compute_region_instance_group_manager.pool.name}"
}

output "addresses" {
  value = google_compute_address.pool[*].address
}
