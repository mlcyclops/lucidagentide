// Lucid Meeting Hub: one region's Azure capacity (contract SC-1d). Deploy once per region into its own resource group:
//   az deployment group create -g <resource group> -f main.bicep -p <parameters> (README.md)
// It creates the region's network, a media and a TURN scale set whose instances join the relay by themselves
// (meet-linux.sh --attest azure), the region's managed Redis, and the identity the relay's capacity adapter signs in
// as (workload identity federation, no stored secret) with exactly the rights its ARM calls need. No secret is a
// parameter or an output.

targetScope = 'resourceGroup'

@description('Azure location of every resource of the region.')
param location string = resourceGroup().location

@description('Lucid region name: relay.json region, the media_pools key and the capacity policy region (lower-case letters, digits and hyphens).')
@minLength(1)
@maxLength(32)
param region string

@description('Prefix of the resource names.')
@minLength(1)
@maxLength(24)
param namePrefix string = take('lucid-${region}', 24)

@description('The relay\'s nodes port as nodes reach it (relay.json nodes_public), https://host:port with no path.')
param relayNodesUrl string

@description('The organization CA certificate (PEM): the nodes check the relay\'s nodes port with it (meet-linux.sh --ca).')
param orgCaPem string

@description('HTTPS URL of the pinned meet-linux.sh the instances run.')
param meetLinuxScriptUrl string

@description('SHA-256 (lower-case hex) of that meet-linux.sh; an instance refuses any other file.')
@minLength(64)
@maxLength(64)
param meetLinuxScriptSha256 string

@description('DNS domain of the node names: each instance serves as ip-<a>-<b>-<c>-<d>.<nodeDomain> (one A record per public IP prefix address).')
param nodeDomain string

@description('Name of the Key Vault (Azure role-based access control) holding the node certificate.')
param keyVaultName string

@description('Resource group of that Key Vault, in this subscription.')
param keyVaultResourceGroup string = resourceGroup().name

@description('Name of the Key Vault certificate for *.<nodeDomain> (publicly trusted, with its private key).')
param tlsCertificateName string

@description('Linux administrator user name of the instances.')
param adminUsername string = 'lucidadmin'

@description('SSH public key of the administrator (OpenSSH format). No inbound SSH rule exists; reach instances through Azure Bastion.')
param adminSshPublicKey string

@description('Address space of the region\'s virtual network.')
param vnetAddressPrefix string = '10.40.0.0/16'

@description('Address range of the media subnet.')
param mediaSubnetPrefix string = '10.40.1.0/24'

@description('Address range of the TURN subnet.')
param turnSubnetPrefix string = '10.40.2.0/24'

@description('Address range of the Redis (private endpoint) subnet.')
param redisSubnetPrefix string = '10.40.3.0/27'

@description('Sources of call traffic to the media and TURN ports: [\'*\'] for anyone, or the address ranges of the region\'s people.')
param clientAddressPrefixes array = [
  '*'
]

@description('Virtual machine size of the media nodes.')
param mediaVmSize string = 'Standard_F8s_v2'

@description('Media instance count at deployment: the capacity policy media.min (on a later redeploy, the current count).')
@minValue(1)
param mediaCapacity int = 2

@description('The capacity policy media.max; sizes the media public IP prefix (at most 16).')
@minValue(1)
@maxValue(16)
param mediaMaxCapacity int = 12

@description('Virtual machine size of the TURN nodes.')
param turnVmSize string = 'Standard_F4s_v2'

@description('TURN instance count at deployment: the capacity policy turn.min (on a later redeploy, the current count).')
@minValue(1)
param turnCapacity int = 1

@description('The capacity policy turn.max; sizes the TURN public IP prefix (at most 16).')
@minValue(1)
@maxValue(16)
param turnMaxCapacity int = 4

@description('Tier of the managed Redis.')
@allowed([
  'Standard'
  'Premium'
])
param redisSku string = 'Standard'

@description('Size of the managed Redis within its tier (C0 to C6 for Standard, P1 to P5 for Premium).')
@minValue(0)
@maxValue(6)
param redisCapacity int = 1

@description('Issuer URL of the organization\'s OIDC issuer whose short-lived token the relay presents (relay.json azure.token_file).')
param federationIssuer string

@description('Subject (sub claim) of that token.')
param federationSubject string

module identity 'modules/identity.bicep' = {
  name: 'lucid-identity'
  params: {
    location: location
    namePrefix: namePrefix
    federationIssuer: federationIssuer
    federationSubject: federationSubject
  }
}

module network 'modules/network.bicep' = {
  name: 'lucid-network'
  params: {
    location: location
    namePrefix: namePrefix
    vnetAddressPrefix: vnetAddressPrefix
    mediaSubnetPrefix: mediaSubnetPrefix
    turnSubnetPrefix: turnSubnetPrefix
    redisSubnetPrefix: redisSubnetPrefix
    clientAddressPrefixes: clientAddressPrefixes
    adapterPrincipalId: identity.outputs.principalId
    subnetJoinRoleId: identity.outputs.subnetJoinRoleId
  }
}

module redis 'modules/redis.bicep' = {
  name: 'lucid-redis'
  params: {
    location: location
    namePrefix: namePrefix
    skuName: redisSku
    skuCapacity: redisCapacity
    vnetId: network.outputs.vnetId
    subnetId: network.outputs.redisSubnetId
  }
}

resource vault 'Microsoft.KeyVault/vaults@2023-07-01' existing = {
  name: keyVaultName
  scope: resourceGroup(keyVaultResourceGroup)
}

var bootstrapSettings = {
  relay: relayNodesUrl
  script_url: meetLinuxScriptUrl
  script_sha256: toLower(meetLinuxScriptSha256)
  node_domain: nodeDomain
  vault_uri: vault.properties.vaultUri
  cert_name: tlsCertificateName
  arm: environment().resourceManager
  vault_resource: 'https://${substring(environment().suffixes.keyvaultDns, 1)}'
}

module media 'modules/scaleset.bicep' = {
  name: 'lucid-media'
  params: {
    location: location
    namePrefix: namePrefix
    role: 'media'
    region: region
    vmSize: mediaVmSize
    capacity: mediaCapacity
    maxCapacity: mediaMaxCapacity
    subnetId: network.outputs.mediaSubnetId
    adminUsername: adminUsername
    adminSshPublicKey: adminSshPublicKey
    bootstrapSettings: bootstrapSettings
    orgCaPem: orgCaPem
    adapterPrincipalId: identity.outputs.principalId
    scaleSetRoleId: identity.outputs.scaleSetRoleId
    prefixJoinRoleId: identity.outputs.prefixJoinRoleId
  }
}

module turn 'modules/scaleset.bicep' = {
  name: 'lucid-turn'
  params: {
    location: location
    namePrefix: namePrefix
    role: 'turn'
    region: region
    vmSize: turnVmSize
    capacity: turnCapacity
    maxCapacity: turnMaxCapacity
    subnetId: network.outputs.turnSubnetId
    adminUsername: adminUsername
    adminSshPublicKey: adminSshPublicKey
    bootstrapSettings: bootstrapSettings
    orgCaPem: orgCaPem
    adapterPrincipalId: identity.outputs.principalId
    scaleSetRoleId: identity.outputs.scaleSetRoleId
    prefixJoinRoleId: identity.outputs.prefixJoinRoleId
  }
}

module certificateAccess 'modules/keyvault-access.bicep' = {
  name: 'lucid-certificate-access'
  scope: resourceGroup(keyVaultResourceGroup)
  params: {
    vaultName: keyVaultName
    certificateName: tlsCertificateName
    principalIds: [
      media.outputs.instancePrincipalId
      turn.outputs.instancePrincipalId
    ]
  }
}

@description('relay.json azure.tenant.')
output tenantId string = identity.outputs.tenantId

@description('relay.json azure.client_id.')
output clientId string = identity.outputs.clientId

@description('Capacity policy provider.subscription.')
output subscriptionId string = subscription().subscriptionId

@description('Capacity policy provider.location.')
output providerLocation string = location

@description('Capacity policy provider.scale_sets.media.')
output mediaScaleSetId string = media.outputs.scaleSetId

@description('Capacity policy provider.scale_sets.turn.')
output turnScaleSetId string = turn.outputs.scaleSetId

@description('relay.json media_pools.<region>.address host (TLS, port redisPort).')
output redisHost string = redis.outputs.host

@description('relay.json media_pools.<region>.address port (TLS).')
output redisPort int = redis.outputs.port

@description('Resource name of the managed Redis (az redis list-keys, for the relay\'s password_file).')
output redisName string = redis.outputs.name

@description('Media public IP prefix: one A record ip-<a>-<b>-<c>-<d>.<nodeDomain> per address.')
output mediaPublicIpPrefix string = media.outputs.publicIpPrefix

@description('TURN public IP prefix: one A record ip-<a>-<b>-<c>-<d>.<nodeDomain> per address.')
output turnPublicIpPrefix string = turn.outputs.publicIpPrefix
