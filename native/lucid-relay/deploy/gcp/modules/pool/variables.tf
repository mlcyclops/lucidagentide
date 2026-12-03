variable "name" {
  description = "The pool's name: the group, its instances' name prefix, the network tag and the lucid-pool label."
  type        = string
}

variable "role" {
  description = "media or turn."
  type        = string

  validation {
    condition     = contains(["media", "turn"], var.role)
    error_message = "role must be media or turn."
  }
}

variable "project" {
  type = string
}

variable "gcp_region" {
  type = string
}

variable "bootstrap" {
  description = "The bootstrap settings (env.json without role and pool)."
  type        = map(string)
}

variable "bootstrap_script" {
  description = "The text of node-bootstrap.sh."
  type        = string
}

variable "org_ca_pem" {
  description = "The organization CA certificate (PEM)."
  type        = string
}

variable "image" {
  type = string
}

variable "machine_type" {
  type = string
}

variable "capacity" {
  description = "Instances at the first deployment."
  type        = number
}

variable "max_capacity" {
  description = "The number of the pool's reserved addresses."
  type        = number
}

variable "subnetwork" {
  type = string
}

variable "service_account" {
  type = string
}

variable "dns_managed_zone" {
  type = string
}

variable "node_domain" {
  type = string
}
