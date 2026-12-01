// The region's managed Redis (contract SC-1 P26, SC-1d): Azure Cache for Redis joining the region's media nodes into
// one LiveKit cluster. TLS only (the non-TLS port off, TLS 1.2 or later), no public network access, reached through
// a private endpoint in the Redis subnet whose network security group admits the media subnet only. The access key
// is never an output: the operator copies it into the relay's password_file (README).

@description('Azure location of the cache.')
param location string

@description('Prefix of the resource names.')
param namePrefix string

@description('Tier of the cache.')
@allowed([
  'Standard'
  'Premium'
])
param skuName string

@description('Size within the tier: C0 to C6 for Standard, P1 to P5 for Premium.')
@minValue(0)
@maxValue(6)
param skuCapacity int

@description('Resource id of the virtual network (private DNS link).')
param vnetId string

@description('Resource id of the Redis subnet (private endpoint).')
param subnetId string

resource cache 'Microsoft.Cache/redis@2024-03-01' = {
  name: '${namePrefix}-redis-${uniqueString(resourceGroup().id)}'
  location: location
  properties: {
    sku: {
      name: skuName
      family: skuName == 'Premium' ? 'P' : 'C'
      capacity: skuCapacity
    }
    enableNonSslPort: false
    minimumTlsVersion: '1.2'
    publicNetworkAccess: 'Disabled'
    redisVersion: '6'
  }
}

resource zone 'Microsoft.Network/privateDnsZones@2020-06-01' = {
  name: 'privatelink.redis.cache.windows.net'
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
            'redisCache'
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

@description('Resource name of the cache (for az redis list-keys).')
output name string = cache.name

@description('Host name of the cache; it resolves to the private endpoint inside the virtual network.')
output host string = cache.properties.hostName

@description('TLS port of the cache.')
output port int = cache.properties.sslPort
