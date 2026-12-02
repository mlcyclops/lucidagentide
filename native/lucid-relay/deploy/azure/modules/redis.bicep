// The region's managed Redis (contract SC-1 P26, SC-1d): Azure Managed Redis joining the region's media nodes into
// one LiveKit cluster. Azure no longer creates Azure Cache for Redis (Microsoft.Cache/redis). One database `default`,
// TLS only (TLS 1.2 or later) on port 10000, the Enterprise clustering policy (one endpoint, so LiveKit talks to it as
// to a single Redis), access key authentication (LiveKit's redis password), no public network access, reached through
// a private endpoint in the Redis subnet whose network security group admits the media subnet only. The access key is
// never an output: the operator copies it into the relay's password_file (README).

@description('Azure location of the cache.')
param location string

@description('Prefix of the resource names.')
param namePrefix string

@description('Azure Managed Redis SKU, for example Balanced_B0, Balanced_B1 or MemoryOptimized_M10.')
param skuName string

@description('Resource id of the virtual network (private DNS link).')
param vnetId string

@description('Resource id of the Redis subnet (private endpoint).')
param subnetId string

// The database's TLS port. Azure Managed Redis serves every database on 10000; network.bicep admits it.
var port = 10000

resource cache 'Microsoft.Cache/redisEnterprise@2025-07-01' = {
  name: '${namePrefix}-redis-${uniqueString(resourceGroup().id)}'
  location: location
  sku: {
    name: skuName
  }
  properties: {
    minimumTlsVersion: '1.2'
    publicNetworkAccess: 'Disabled'
  }
}

resource database 'Microsoft.Cache/redisEnterprise/databases@2025-07-01' = {
  parent: cache
  name: 'default'
  properties: {
    clientProtocol: 'Encrypted'
    port: port
    clusteringPolicy: 'EnterpriseCluster'
    evictionPolicy: 'NoEviction'
    accessKeysAuthentication: 'Enabled'
  }
}

resource zone 'Microsoft.Network/privateDnsZones@2020-06-01' = {
  name: 'privatelink.redis.azure.net'
  location: 'global'
}

resource zoneLink 'Microsoft.Network/privateDnsZones/virtualNetworkLinks@2020-06-01' = {
  parent: zone
  name: '${namePrefix}-vnet'
  location: 'global'
  properties: {
    registrationEnabled: false
    virtualNetwork: {
      id: vnetId
    }
  }
}

resource endpoint 'Microsoft.Network/privateEndpoints@2024-05-01' = {
  name: '${namePrefix}-redis-pe'
  location: location
  // The cluster takes a private endpoint once its database exists.
  dependsOn: [
    database
  ]
  properties: {
    subnet: {
      id: subnetId
    }
    privateLinkServiceConnections: [
      {
        name: 'redis'
        properties: {
          privateLinkServiceId: cache.id
          groupIds: [
            'redisEnterprise'
          ]
        }
      }
    ]
  }
}

resource endpointDns 'Microsoft.Network/privateEndpoints/privateDnsZoneGroups@2024-05-01' = {
  parent: endpoint
  name: 'redis'
  properties: {
    privateDnsZoneConfigs: [
      {
        name: 'redis'
        properties: {
          privateDnsZoneId: zone.id
        }
      }
    ]
  }
}

@description('Resource id of the database (its listKeys action gives the access key, README).')
output databaseId string = database.id

@description('Host name of the cache; it resolves to the private endpoint inside the virtual network.')
output host string = cache.properties.hostName

@description('TLS port of the database.')
output port int = port
