# The relay's federated role (P4: no stored key) and the nodes' instance profile role, each with only what the relay
# and the nodes call. The roles are account-wide (relay.json names one of each); every region attaches its own inline
# policy for its own groups, Elastic IPs and secret.

data "aws_caller_identity" "current" {}

data "aws_partition" "current" {}

locals {
  account     = data.aws_caller_identity.current.account_id
  partition   = data.aws_partition.current.partition
  issuer_host = trimprefix(var.federation_issuer_url, "https://")
  oidc_arn    = "arn:${local.partition}:iam::${local.account}:oidc-provider/${local.issuer_host}"
  # The role names, once the roles exist (made here or by the first region's deployment).
  capacity_role_name = var.create_shared ? aws_iam_role.capacity[0].name : var.capacity_role_name
  node_role_name     = var.create_shared ? aws_iam_role.node[0].name : var.node_role_name
}

# ---- the relay's identity: workload identity federation from the organization's OIDC issuer ----

resource "aws_iam_openid_connect_provider" "relay" {
  count           = var.create_shared ? 1 : 0
  url             = var.federation_issuer_url
  client_id_list  = [var.federation_audience]
  thumbprint_list = length(var.federation_thumbprints) > 0 ? var.federation_thumbprints : null
}

data "aws_iam_policy_document" "capacity_trust" {
  statement {
    sid     = "RelayFederatedToken"
    actions = ["sts:AssumeRoleWithWebIdentity"]

    principals {
      type        = "Federated"
      identifiers = [local.oidc_arn]
    }

    condition {
      test     = "StringEquals"
      variable = "${local.issuer_host}:sub"
      values   = [var.federation_subject]
    }

    condition {
      test     = "StringEquals"
      variable = "${local.issuer_host}:aud"
      values   = [var.federation_audience]
    }
  }
}

resource "aws_iam_role" "capacity" {
  count                = var.create_shared ? 1 : 0
  name                 = var.capacity_role_name
  description          = "Lucid Meeting Hub capacity controller (the relay, by workload identity federation)"
  assume_role_policy   = data.aws_iam_policy_document.capacity_trust.json
  max_session_duration = 3600

  depends_on = [aws_iam_openid_connect_provider.relay]
}

data "aws_iam_policy_document" "capacity" {
  statement {
    sid       = "ResizeAndTerminateTheRegionsGroups"
    actions   = ["autoscaling:SetDesiredCapacity", "autoscaling:TerminateInstanceInAutoScalingGroup"]
    resources = [module.media.group_arn, module.turn.group_arn]
  }

  # DescribeInstances has no resource-level permissions: the attested join reads the instance's state, owner, zone
  # and Auto Scaling group tag.
  statement {
    sid       = "ReadInstancesForJoins"
    actions   = ["ec2:DescribeInstances"]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "capacity" {
  name   = "${local.prefix}-capacity"
  role   = local.capacity_role_name
  policy = data.aws_iam_policy_document.capacity.json
}

# ---- the nodes' identity: the instance profile role, trusted by EC2 only ----

data "aws_iam_policy_document" "node_trust" {
  statement {
    sid     = "Ec2Only"
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["ec2.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "node" {
  count              = var.create_shared ? 1 : 0
  name               = var.node_role_name
  description        = "Lucid Meeting Hub media and TURN nodes (their sessions prove the attested join)"
  assume_role_policy = data.aws_iam_policy_document.node_trust.json
}

data "aws_iam_policy_document" "node" {
  statement {
    sid       = "TheNodeCertificate"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [var.tls_secret_arn]
  }

  statement {
    sid       = "FindPoolAddresses"
    actions   = ["ec2:DescribeAddresses"]
    resources = ["*"]
  }

  # An instance takes a free Elastic IP of its own pool; both carry the pool's tag.
  statement {
    sid     = "TakeAPoolAddress"
    actions = ["ec2:AssociateAddress"]
    resources = [
      "arn:${local.partition}:ec2:${var.aws_region}:${local.account}:elastic-ip/*",
      "arn:${local.partition}:ec2:${var.aws_region}:${local.account}:instance/*",
      "arn:${local.partition}:ec2:${var.aws_region}:${local.account}:network-interface/*",
    ]

    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/lucid-pool"
      values   = [module.media.pool, module.turn.pool]
    }
  }
}

resource "aws_iam_role_policy" "node" {
  name   = "${local.prefix}-node"
  role   = local.node_role_name
  policy = data.aws_iam_policy_document.node.json
}

resource "aws_iam_instance_profile" "node" {
  name = "${local.prefix}-node"
  role = local.node_role_name
}
