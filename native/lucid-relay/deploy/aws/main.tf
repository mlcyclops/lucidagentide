# Lucid Meeting Hub capacity for one region on AWS (contract SC-1 revision 6, SC-1f): the media and TURN Auto Scaling
# groups the relay's capacity controller resizes, each node with its own public address from the pool's Elastic IPs,
# the region's managed Redis (ElastiCache, TLS), and the federated and node identities. See README.md.

locals {
  prefix = var.name_prefix != "" ? var.name_prefix : "lucid-${var.region}"
  azs    = slice(data.aws_availability_zones.available.names, 0, 2)
  ami_id = var.ami_id != "" ? var.ami_id : data.aws_ami.ubuntu[0].id

  # The bootstrap settings every node reads from /etc/lucid-bootstrap/env.json (no secret).
  bootstrap = {
    region         = var.region
    relay          = var.relay_nodes_url
    script_url     = var.meet_linux_script_url
    script_sha256  = var.meet_linux_script_sha256
    node_domain    = var.node_domain
    tls_secret_arn = var.tls_secret_arn
  }
}

data "aws_availability_zones" "available" {
  state = "available"
}

data "aws_ami" "ubuntu" {
  count       = var.ami_id == "" ? 1 : 0
  most_recent = true
  owners      = ["099720109477"]

  filter {
    name   = "name"
    values = ["ubuntu/images/hvm-ssd-gp3/ubuntu-noble-24.04-amd64-server-*"]
  }

  filter {
    name   = "virtualization-type"
    values = ["hvm"]
  }
}

# ---- network ----

resource "aws_vpc" "main" {
  cidr_block           = var.vpc_cidr
  enable_dns_support   = true
  enable_dns_hostnames = true

  tags = { Name = "${local.prefix}-vpc" }
}

resource "aws_internet_gateway" "main" {
  vpc_id = aws_vpc.main.id
  tags   = { Name = "${local.prefix}-igw" }
}

# The nodes' subnets: each instance starts with a public address (for its bootstrap) and then takes one of its pool's
# Elastic IPs.
resource "aws_subnet" "public" {
  count                   = 2
  vpc_id                  = aws_vpc.main.id
  availability_zone       = local.azs[count.index]
  cidr_block              = cidrsubnet(var.vpc_cidr, 8, count.index + 1)
  map_public_ip_on_launch = true

  tags = { Name = "${local.prefix}-nodes-${count.index}" }
}

# Redis only: no route to the internet.
resource "aws_subnet" "private" {
  count             = 2
  vpc_id            = aws_vpc.main.id
  availability_zone = local.azs[count.index]
  cidr_block        = cidrsubnet(var.vpc_cidr, 8, count.index + 11)

  tags = { Name = "${local.prefix}-redis-${count.index}" }
}

resource "aws_route_table" "public" {
  vpc_id = aws_vpc.main.id

  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.main.id
  }

  tags = { Name = "${local.prefix}-public" }
}

resource "aws_route_table_association" "public" {
  count          = 2
  subnet_id      = aws_subnet.public[count.index].id
  route_table_id = aws_route_table.public.id
}

# ---- security groups: exactly the SC-1b ports; LiveKit's metrics (6789) stay on loopback ----

resource "aws_security_group" "media" {
  name        = "${local.prefix}-media"
  description = "Lucid media nodes: LiveKit behind Caddy (TCP 7443), RTC over TCP 7881 and UDP 50000 to 60000"
  vpc_id      = aws_vpc.main.id

  ingress {
    description = "LiveKit signaling (Caddy, TLS)"
    protocol    = "tcp"
    from_port   = 7443
    to_port     = 7443
    cidr_blocks = var.client_cidrs
  }

  ingress {
    description = "LiveKit RTC over TCP"
    protocol    = "tcp"
    from_port   = 7881
    to_port     = 7881
    cidr_blocks = var.client_cidrs
  }

  ingress {
    description = "LiveKit RTC over UDP"
    protocol    = "udp"
    from_port   = 50000
    to_port     = 60000
    cidr_blocks = var.client_cidrs
  }

  egress {
    description = "Nodes port of the relay, Redis, package mirrors, GitHub, AWS APIs"
    protocol    = "-1"
    from_port   = 0
    to_port     = 0
    cidr_blocks = ["0.0.0.0/0"]
  }

  tags = { Name = "${local.prefix}-media" }
}

resource "aws_security_group" "turn" {
  name        = "${local.prefix}-turn"
  description = "Lucid TURN nodes: UDP and TCP 3478, TCP 5349, relay ports UDP 49160 to 49260"
  vpc_id      = aws_vpc.main.id

  ingress {
    description = "TURN over UDP"
    protocol    = "udp"
    from_port   = 3478
    to_port     = 3478
    cidr_blocks = var.client_cidrs
  }

  ingress {
    description = "TURN over TCP"
    protocol    = "tcp"
    from_port   = 3478
    to_port     = 3478
    cidr_blocks = var.client_cidrs
  }

  ingress {
    description = "TURN over TLS"
    protocol    = "tcp"
    from_port   = 5349
    to_port     = 5349
    cidr_blocks = var.client_cidrs
  }

  ingress {
    description = "TURN relay ports"
    protocol    = "udp"
    from_port   = 49160
    to_port     = 49260
    cidr_blocks = var.client_cidrs
  }

  egress {
    description = "Nodes port of the relay, package mirrors, AWS APIs, relayed peers"
    protocol    = "-1"
    from_port   = 0
    to_port     = 0
    cidr_blocks = ["0.0.0.0/0"]
  }

  tags = { Name = "${local.prefix}-turn" }
}

resource "aws_security_group" "redis" {
  name        = "${local.prefix}-redis"
  description = "Lucid region Redis: TLS on 6379 from the media nodes only"
  vpc_id      = aws_vpc.main.id

  ingress {
    description     = "Redis over TLS from the media nodes"
    protocol        = "tcp"
    from_port       = 6379
    to_port         = 6379
    security_groups = [aws_security_group.media.id]
  }

  tags = { Name = "${local.prefix}-redis" }
}

# ---- the pools ----

module "media" {
  source = "./modules/pool"

  name                  = "${local.prefix}-media"
  role                  = "media"
  bootstrap             = local.bootstrap
  bootstrap_script      = file("${path.module}/node-bootstrap.sh")
  org_ca_pem            = var.org_ca_pem
  ami_id                = local.ami_id
  instance_type         = var.media_instance_type
  capacity              = var.media_capacity
  max_capacity          = var.media_max_capacity
  subnet_ids            = aws_subnet.public[*].id
  security_group_id     = aws_security_group.media.id
  instance_profile_name = aws_iam_instance_profile.node.name
  ssh_key_name          = var.ssh_key_name
  route53_zone_id       = var.route53_zone_id
  node_domain           = var.node_domain
}

module "turn" {
  source = "./modules/pool"

  name                  = "${local.prefix}-turn"
  role                  = "turn"
  bootstrap             = local.bootstrap
  bootstrap_script      = file("${path.module}/node-bootstrap.sh")
  org_ca_pem            = var.org_ca_pem
  ami_id                = local.ami_id
  instance_type         = var.turn_instance_type
  capacity              = var.turn_capacity
  max_capacity          = var.turn_max_capacity
  subnet_ids            = aws_subnet.public[*].id
  security_group_id     = aws_security_group.turn.id
  instance_profile_name = aws_iam_instance_profile.node.name
  ssh_key_name          = var.ssh_key_name
  route53_zone_id       = var.route53_zone_id
  node_domain           = var.node_domain
}
