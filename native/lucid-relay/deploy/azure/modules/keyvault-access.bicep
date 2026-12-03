// Read access of the scale sets' system-assigned identities to the one Key Vault certificate the nodes serve
// (contract SC-1d): Key Vault Secrets User on that certificate's secret only, in the vault's resource group. The vault
// uses Azure role-based access control (enableRbacAuthorization).

@description('Name of the Key Vault holding the node certificate.')
param vaultName string

@description('Name of the Key Vault certificate (its secret has the same name).')
param certificateName string

@description('Object (principal) ids of the scale sets\' system-assigned identities.')
param principalIds array

// Key Vault Secrets User: read a secret's value.
var secretsUserRoleId = subscriptionResourceId('Microsoft.Authorization/roleDefinitions', '4633458b-17de-408a-b874-0445c86b69e6')

resource vault 'Microsoft.KeyVault/vaults@2023-07-01' existing = {
  name: vaultName

  resource certificateSecret 'secrets' existing = {
    name: certificateName
  }
}

resource readers 'Microsoft.Authorization/roleAssignments@2022-04-01' = [
  for principalId in principalIds: {
    name: guid(vault::certificateSecret.id, principalId, secretsUserRoleId)
    scope: vault::certificateSecret
    properties: {
      roleDefinitionId: secretsUserRoleId
      principalId: principalId
      principalType: 'ServicePrincipal'
    }
  }
]
