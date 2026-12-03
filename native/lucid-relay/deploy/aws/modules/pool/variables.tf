variable "name" {
  description = "The pool's name: the group, the launch template and the lucid-pool tag."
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

variable "bootstrap" {
  description = "The bootstrap settings shared by both pools (env.json without role and pool)."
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

variable "ami_id" {
  type = string
}

variable "instance_type" {
  type = string
}

variable "capacity" {
  description = "Instances at the first deployment."
  type        = number
}

variable "max_capacity" {
  description = "The group's maximum and the number of the pool's Elastic IPs."
  type        = number
}

variable "subnet_ids" {
  type = list(string)
}

variable "security_group_id" {
  type = string
}

variable "instance_profile_name" {
  type = string
}

variable "ssh_key_name" {
  type = string
}

variable "route53_zone_id" {
  type = string
}

variable "node_domain" {
  type = string
}
