# One pool (media or TURN) of a region: its Elastic IPs (every address the pool can ever use, so their DNS records are
# made once and never dangle), the launch template (IMDSv2 only, the node instance profile, cloud-init running the
# bootstrap) and the Auto Scaling group the capacity controller resizes.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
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

resource "aws_eip" "pool" {
  count  = var.max_capacity
  domain = "vpc"

  tags = {
    Name         = "${var.name}-${count.index}"
    "lucid-pool" = var.name
  }
}

resource "aws_route53_record" "pool" {
  count   = var.route53_zone_id != "" ? var.max_capacity : 0
  zone_id = var.route53_zone_id
  name    = "ip-${replace(aws_eip.pool[count.index].public_ip, ".", "-")}.${var.node_domain}"
  type    = "A"
  ttl     = 300
  records = [aws_eip.pool[count.index].public_ip]
}

resource "aws_launch_template" "pool" {
  name                   = var.name
  image_id               = var.ami_id
  instance_type          = var.instance_type
  key_name               = var.ssh_key_name != "" ? var.ssh_key_name : null
  update_default_version = true
  user_data              = base64encode(local.cloud_init)

  iam_instance_profile {
    name = var.instance_profile_name
  }

  network_interfaces {
    associate_public_ip_address = true
    delete_on_termination       = true
    security_groups             = [var.security_group_id]
  }

  # IMDSv2 only, one hop: containers on the node cannot reach the instance's credentials.
  metadata_options {
    http_endpoint               = "enabled"
    http_tokens                 = "required"
    http_put_response_hop_limit = 1
  }

  block_device_mappings {
    device_name = "/dev/sda1"

    ebs {
      volume_size           = 30
      volume_type           = "gp3"
      encrypted             = true
      delete_on_termination = true
    }
  }

  tag_specifications {
    resource_type = "instance"
    tags          = { Name = var.name, "lucid-pool" = var.name }
  }

  tag_specifications {
    resource_type = "network-interface"
    tags          = { Name = var.name, "lucid-pool" = var.name }
  }

  tag_specifications {
    resource_type = "volume"
    tags          = { Name = var.name, "lucid-pool" = var.name }
  }
}

resource "aws_autoscaling_group" "pool" {
  name                = var.name
  min_size            = 0
  max_size            = var.max_capacity
  desired_capacity    = var.capacity
  vpc_zone_identifier = var.subnet_ids
  health_check_type   = "EC2"

  launch_template {
    id      = aws_launch_template.pool.id
    version = "$Latest"
  }

  tag {
    key                 = "lucid-pool"
    value               = var.name
    propagate_at_launch = true
  }

  # The capacity controller owns the count after the first deployment.
  lifecycle {
    ignore_changes = [desired_capacity]
  }
}
