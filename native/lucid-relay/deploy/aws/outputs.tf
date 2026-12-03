output "capacity_role_arn" {
  description = "relay.json aws.role_arn"
  value       = "arn:${local.partition}:iam::${local.account}:role/${local.capacity_role_name}"
}

output "node_role_name" {
  description = "relay.json aws.node_role"
  value       = local.node_role_name
}

output "policy_provider" {
  description = "The capacity policy's regions.<region>.provider for this region"
  value = {
    kind    = "aws"
    account = local.account
    region  = var.aws_region
    auto_scaling_groups = {
      media = module.media.group_name
      turn  = module.turn.group_name
    }
  }
}

output "redis_address" {
  description = "relay.json media_pools.<region>.address (with \"tls\": true)"
  value       = "${aws_elasticache_replication_group.redis.primary_endpoint_address}:6379"
}

output "redis_auth_secret_arn" {
  description = "Secrets Manager secret with the Redis AUTH token, for the relay's password_file"
  value       = aws_secretsmanager_secret.redis.arn
}

output "media_addresses" {
  description = "The media pool's Elastic IPs: one DNS A record ip-<a>-<b>-<c>-<d>.<node_domain> each"
  value       = module.media.addresses
}

output "turn_addresses" {
  description = "The TURN pool's Elastic IPs: one DNS A record each"
  value       = module.turn.addresses
}
