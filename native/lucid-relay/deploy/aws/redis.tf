# The region's managed Redis for LiveKit (P26): ElastiCache, two nodes in two zones with automatic failover, TLS
# required, encrypted at rest, AUTH. The token is drawn here and kept in Secrets Manager for the relay's
# password_file; it is in the Terraform state too, so keep the state in an encrypted backend.

resource "random_password" "redis" {
  length  = 64
  special = false
}

resource "aws_elasticache_subnet_group" "redis" {
  name       = "${local.prefix}-redis"
  subnet_ids = aws_subnet.private[*].id
}

resource "aws_elasticache_replication_group" "redis" {
  replication_group_id       = substr("${local.prefix}-redis", 0, 40)
  description                = "Lucid Meeting Hub ${var.region} LiveKit cluster"
  engine                     = "redis"
  engine_version             = "7.1"
  node_type                  = var.redis_node_type
  num_cache_clusters         = 2
  port                       = 6379
  automatic_failover_enabled = true
  multi_az_enabled           = true
  subnet_group_name          = aws_elasticache_subnet_group.redis.name
  security_group_ids         = [aws_security_group.redis.id]
  at_rest_encryption_enabled = true
  transit_encryption_enabled = true
  auth_token                 = random_password.redis.result
  apply_immediately          = true
}

resource "aws_secretsmanager_secret" "redis" {
  name        = "${local.prefix}/redis-auth"
  description = "AUTH token of ${local.prefix}-redis (relay.json media_pools.${var.region}.password_file)"
}

resource "aws_secretsmanager_secret_version" "redis" {
  secret_id     = aws_secretsmanager_secret.redis.id
  secret_string = random_password.redis.result
}
