variable "region" {
  description = "Lucid region name: relay.json region, the media_pools key and the capacity policy region (lower-case letters, digits, hyphens)."
  type        = string

  validation {
    condition     = can(regex("^[a-z0-9][a-z0-9-]{0,31}$", var.region))
    error_message = "region must be 1 to 32 lower-case letters, digits and hyphens."
  }
}

variable "project" {
  description = "Google Cloud project id of every resource here; also the policy's provider.project."
  type        = string

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{4,28}[a-z0-9]$", var.project))
    error_message = "project must be a Google Cloud project id."
  }
}

variable "gcp_region" {
  description = "Google Cloud region (us-east1, europe-west4); also the policy's provider.region."
  type        = string

  validation {
    condition     = can(regex("^[a-z]+(-[a-z]+)*-[a-z]+[0-9]{1,2}$", var.gcp_region))
    error_message = "gcp_region must be a Google Cloud region name such as us-east1."
  }
}

variable "name_prefix" {
  description = "Prefix of the resource names (at most 20 characters). Empty: lucid-<region>."
  type        = string
  default     = ""

  validation {
    condition     = length(var.name_prefix) <= 20 && can(regex("^([a-z][a-z0-9-]*)?$", var.name_prefix))
    error_message = "name_prefix must be at most 20 lower-case letters, digits and hyphens, starting with a letter."
  }
}

variable "create_shared" {
  description = "Create the project-wide pieces: the APIs, the workload identity pool and provider, the two service accounts and the two custom roles. True for the first region in a project, false for the others (they add their own conditional bindings)."
  type        = bool
  default     = true
}

variable "wif_pool_id" {
  description = "Workload identity pool of the relay's issuer."
  type        = string
  default     = "lucid-relay"
}

variable "wif_provider_id" {
  description = "Provider of that pool (relay.json gcp.audience names it)."
  type        = string
  default     = "relay-issuer"
}

variable "capacity_service_account" {
  description = "Account id of the service account the relay impersonates (relay.json gcp.service_account)."
  type        = string
  default     = "lucid-meet-capacity"
}

variable "node_service_account" {
  description = "Account id of the nodes' service account."
  type        = string
  default     = "lucid-meet-node"
}

variable "relay_nodes_url" {
  description = "The relay's nodes port as nodes reach it (relay.json nodes_public, exactly: the identity token's audience is built from it), https://host:port, no path."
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

variable "tls_secret_id" {
  description = "Secret Manager secret (id, in this project) holding the wildcard certificate for *.<node_domain> and its key, one PEM text (leaf, issuing CAs, then the private key). One secret per region."
  type        = string
}

variable "dns_managed_zone" {
  description = "Cloud DNS managed zone of node_domain; when set, the A record of every pool address is made here. Empty: make them yourself."
  type        = string
  default     = ""
}

variable "subnet_cidr" {
  description = "The nodes' subnet."
  type        = string
  default     = "10.60.0.0/20"
}

variable "client_cidrs" {
  description = "Sources allowed to the media and TURN ports: 0.0.0.0/0 or your people's ranges."
  type        = list(string)
  default     = ["0.0.0.0/0"]
}

variable "image" {
  description = "Boot image of the nodes."
  type        = string
  default     = "ubuntu-os-cloud/ubuntu-2404-lts-amd64"
}

variable "media_machine_type" {
  description = "Media node machine type (size C of the operator guide)."
  type        = string
  default     = "n2-standard-8"
}

variable "media_capacity" {
  description = "Media instances at the first deployment: the policy's media.min. Later deployments leave the count to the capacity controller."
  type        = number
  default     = 2
}

variable "media_max_capacity" {
  description = "The policy's media.max: the number of reserved addresses of the media pool (at most 16)."
  type        = number
  default     = 12

  validation {
    condition     = var.media_max_capacity >= 1 && var.media_max_capacity <= 16
    error_message = "media_max_capacity must be 1 to 16."
  }
}

variable "turn_machine_type" {
  description = "TURN node machine type."
  type        = string
  default     = "n2-standard-4"
}

variable "turn_capacity" {
  description = "TURN instances at the first deployment: the policy's turn.min."
  type        = number
  default     = 1
}

variable "turn_max_capacity" {
  description = "The policy's turn.max: the TURN pool's reserved addresses (at most 16)."
  type        = number
  default     = 4

  validation {
    condition     = var.turn_max_capacity >= 1 && var.turn_max_capacity <= 16
    error_message = "turn_max_capacity must be 1 to 16."
  }
}

variable "redis_memory_size_gb" {
  description = "Memorystore for Redis size (Standard tier: a replica in another zone with automatic failover)."
  type        = number
  default     = 5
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

variable "federation_audiences" {
  description = "Audiences (aud) the provider takes. Empty: the provider's own resource name (relay.json gcp.audience, with or without https:)."
  type        = list(string)
  default     = []
}
