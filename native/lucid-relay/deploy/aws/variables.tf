variable "region" {
  description = "Lucid region name: relay.json region, the media_pools key and the capacity policy region (lower-case letters, digits, hyphens)."
  type        = string

  validation {
    condition     = can(regex("^[a-z0-9][a-z0-9-]{0,31}$", var.region))
    error_message = "region must be 1 to 32 lower-case letters, digits and hyphens."
  }
}

variable "aws_region" {
  description = "AWS region of every resource here (us-east-1, eu-central-1); also the policy's provider.region."
  type        = string

  validation {
    condition     = can(regex("^[a-z]{2}(-[a-z]+)+-[0-9]{1,2}$", var.aws_region))
    error_message = "aws_region must be an AWS region name such as us-east-1."
  }
}

variable "name_prefix" {
  description = "Prefix of the resource names (at most 24 characters). Empty: lucid-<region>."
  type        = string
  default     = ""

  validation {
    condition     = length(var.name_prefix) <= 24 && can(regex("^([a-z][a-z0-9-]*)?$", var.name_prefix))
    error_message = "name_prefix must be at most 24 lower-case letters, digits and hyphens, starting with a letter."
  }
}

variable "create_shared" {
  description = "Create the account-wide pieces: the OIDC provider of the relay's issuer and the capacity and node roles. True for the first region in an AWS account, false for the others (they attach their own policies to the same roles)."
  type        = bool
  default     = true
}

variable "capacity_role_name" {
  description = "IAM role the relay's capacity adapter assumes (relay.json aws.role_arn names it)."
  type        = string
  default     = "lucid-meet-capacity"
}

variable "node_role_name" {
  description = "IAM role of the nodes' instance profile (relay.json aws.node_role)."
  type        = string
  default     = "lucid-meet-node"
}

variable "relay_nodes_url" {
  description = "The relay's nodes port as nodes reach it (relay.json nodes_public), https://host:port, no path."
  type        = string

  validation {
    condition     = can(regex("^https://[A-Za-z0-9.:\\[\\]-]+$", var.relay_nodes_url))
    error_message = "relay_nodes_url must be https://host:port with no path."
  }
}

variable "org_ca_pem" {
  description = "The organization CA certificate (PEM) the nodes check the nodes port with. Public, not a secret."
  type        = string
}

variable "meet_linux_script_url" {
  description = "HTTPS URL of the pinned meet-linux.sh."
  type        = string

  validation {
    condition     = startswith(var.meet_linux_script_url, "https://")
    error_message = "meet_linux_script_url must be an https URL."
  }
}

variable "meet_linux_script_sha256" {
  description = "SHA-256 (hex) of that meet-linux.sh; any other file is refused."
  type        = string

  validation {
    condition     = can(regex("^[0-9a-f]{64}$", var.meet_linux_script_sha256))
    error_message = "meet_linux_script_sha256 must be 64 lower-case hex digits."
  }
}

variable "node_domain" {
  description = "DNS domain of the node names ip-<a>-<b>-<c>-<d>.<node_domain>."
  type        = string
}

variable "tls_secret_arn" {
  description = "Secrets Manager secret holding the wildcard certificate for *.<node_domain> and its key, one PEM text (leaf, issuing CAs, then the private key)."
  type        = string

  validation {
    condition     = can(regex("^arn:aws[a-z-]*:secretsmanager:", var.tls_secret_arn))
    error_message = "tls_secret_arn must be a Secrets Manager secret ARN."
  }
}

variable "route53_zone_id" {
  description = "Route 53 hosted zone of node_domain; when set, the A record of every pool address is made here. Empty: make them yourself."
  type        = string
  default     = ""
}

variable "vpc_cidr" {
  description = "Address space of the VPC: two public subnets for the nodes and two private ones for Redis are cut from it."
  type        = string
  default     = "10.50.0.0/16"
}

variable "client_cidrs" {
  description = "Sources allowed to the media and TURN ports: 0.0.0.0/0 or your people's ranges."
  type        = list(string)
  default     = ["0.0.0.0/0"]
}

variable "ami_id" {
  description = "AMI of the nodes. Empty: the newest Canonical Ubuntu 24.04 LTS for x86_64."
  type        = string
  default     = ""
}

variable "ssh_key_name" {
  description = "EC2 key pair for SSH (no SSH rule is made; reach nodes through Session Manager or add one). Empty: none."
  type        = string
  default     = ""
}

variable "media_instance_type" {
  description = "Media node instance type (size C of the operator guide)."
  type        = string
  default     = "c6i.2xlarge"
}

variable "media_capacity" {
  description = "Media instances at the first deployment: the policy's media.min. Later deployments leave the count to the capacity controller."
  type        = number
  default     = 2
}

variable "media_max_capacity" {
  description = "The policy's media.max: the Auto Scaling group's maximum and the number of Elastic IPs in the media pool (at most 16)."
  type        = number
  default     = 12

  validation {
    condition     = var.media_max_capacity >= 1 && var.media_max_capacity <= 16
    error_message = "media_max_capacity must be 1 to 16."
  }
}

variable "turn_instance_type" {
  description = "TURN node instance type."
  type        = string
  default     = "c6i.xlarge"
}

variable "turn_capacity" {
  description = "TURN instances at the first deployment: the policy's turn.min."
  type        = number
  default     = 1
}

variable "turn_max_capacity" {
  description = "The policy's turn.max: the group's maximum and the TURN pool's Elastic IPs (at most 16)."
  type        = number
  default     = 4

  validation {
    condition     = var.turn_max_capacity >= 1 && var.turn_max_capacity <= 16
    error_message = "turn_max_capacity must be 1 to 16."
  }
}

variable "redis_node_type" {
  description = "ElastiCache node type of the region's Redis (two nodes, Multi-AZ)."
  type        = string
  default     = "cache.m7g.large"
}

variable "federation_issuer_url" {
  description = "Issuer URL (iss) of the OIDC token the relay presents, https://..."
  type        = string

  validation {
    condition     = startswith(var.federation_issuer_url, "https://")
    error_message = "federation_issuer_url must be an https URL."
  }
}

variable "federation_subject" {
  description = "Subject (sub) of that token."
  type        = string
}

variable "federation_audience" {
  description = "Audience (aud) of that token."
  type        = string
  default     = "sts.amazonaws.com"
}

variable "federation_thumbprints" {
  description = "Server certificate thumbprints of the issuer for the IAM OIDC provider. Empty: AWS's own trust store (public CAs)."
  type        = list(string)
  default     = []
}
