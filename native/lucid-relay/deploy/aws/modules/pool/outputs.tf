output "group_name" {
  value = aws_autoscaling_group.pool.name
}

output "group_arn" {
  value = aws_autoscaling_group.pool.arn
}

output "pool" {
  description = "The lucid-pool tag of the group's instances and Elastic IPs."
  value       = var.name
}

output "addresses" {
  value = aws_eip.pool[*].public_ip
}
