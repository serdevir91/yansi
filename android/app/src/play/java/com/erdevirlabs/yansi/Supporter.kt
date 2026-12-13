package com.erdevirlabs.yansi

import android.app.Activity
import com.android.billingclient.api.AcknowledgePurchaseParams
import com.android.billingclient.api.BillingClient
import com.android.billingclient.api.BillingClientStateListener
import com.android.billingclient.api.BillingFlowParams
import com.android.billingclient.api.BillingResult
import com.android.billingclient.api.PendingPurchasesParams
import com.android.billingclient.api.ProductDetails
import com.android.billingclient.api.Purchase
import com.android.billingclient.api.PurchasesUpdatedListener
import com.android.billingclient.api.QueryProductDetailsParams
import com.android.billingclient.api.QueryPurchasesParams

/**
 * Google Play build: "Yansi Supporter", a one-time purchase (non-consumable). Yansi stays free;
 * supporters get the extra accent colours and a badge. Entitlement is cached in [Store.supporter]
 * so it works offline; a successful Play query that finds no purchase (refund) clears it.
 */
class Supporter(private val act: Activity, private val host: ExtrasHost, private val store: Store) : PurchasesUpdatedListener {
    companion object {
        const val SOLD = true
        const val PRODUCT = "yansi_supporter"
    }

    val owned: Boolean get() = store.supporter
    var price: String? = null
        private set
    private var details: ProductDetails? = null

    private val client = BillingClient.newBuilder(act)
        .setListener(this)
        .enablePendingPurchases(PendingPurchasesParams.newBuilder().enableOneTimeProducts().build())
        .build()

    init { connect { query(); restore(false) } }

    private fun ui(f: () -> Unit) = act.runOnUiThread { if (!act.isFinishing) f() }

    private fun connect(then: () -> Unit) {
        if (client.isReady) { then(); return }
        client.startConnection(object : BillingClientStateListener {
            override fun onBillingSetupFinished(r: BillingResult) {
                if (r.responseCode == BillingClient.BillingResponseCode.OK) then()
            }
            override fun onBillingServiceDisconnected() {}
        })
    }

    private fun query() {
        val p = QueryProductDetailsParams.newBuilder().setProductList(listOf(
            QueryProductDetailsParams.Product.newBuilder().setProductId(PRODUCT).setProductType(BillingClient.ProductType.INAPP).build()
        )).build()
        client.queryProductDetailsAsync(p) { r, res ->
            if (r.responseCode != BillingClient.BillingResponseCode.OK) return@queryProductDetailsAsync
            details = res.productDetailsList.firstOrNull()
            price = details?.oneTimePurchaseOfferDetails?.formattedPrice
            ui { host.refresh() }
        }
    }

    fun buy() {
        connect {
            val d = details
            if (d == null) { ui { host.showBanner("Google Play is not available right now. Try again later.", true) }; query(); return@connect }
            val params = BillingFlowParams.newBuilder().setProductDetailsParamsList(listOf(
                BillingFlowParams.ProductDetailsParams.newBuilder().setProductDetails(d).build()
            )).build()
            ui { client.launchBillingFlow(act, params) }
        }
    }

    /** Restore Purchases: asks Play which one-time products this Google account owns. */
    fun restore(manual: Boolean) {
        connect {
            client.queryPurchasesAsync(QueryPurchasesParams.newBuilder().setProductType(BillingClient.ProductType.INAPP).build()) { r, list ->
                if (r.responseCode != BillingClient.BillingResponseCode.OK) {
                    if (manual) ui { host.showBanner("Could not reach Google Play: ${r.debugMessage}", true) }
                    return@queryPurchasesAsync
                }
                val mine = list.filter { PRODUCT in it.products }
                mine.forEach { handle(it, quiet = true) }
                if (mine.none { it.purchaseState == Purchase.PurchaseState.PURCHASED }) store.supporter = false
                ui {
                    if (manual) host.showBanner(if (store.supporter) "Supporter restored. Thank you!" else "No Supporter purchase found for this Google account.", !store.supporter)
                    else host.refresh()
                }
            }
        }
    }

    override fun onPurchasesUpdated(r: BillingResult, list: MutableList<Purchase>?) {
        when (r.responseCode) {
            BillingClient.BillingResponseCode.OK -> list?.forEach { handle(it, quiet = false) }
            BillingClient.BillingResponseCode.USER_CANCELED -> ui { host.showBanner("Purchase cancelled.", false) }
            BillingClient.BillingResponseCode.ITEM_ALREADY_OWNED -> restore(true)
            else -> ui { host.showBanner("Purchase failed: ${r.debugMessage.ifBlank { "error ${r.responseCode}" }}", true) }
        }
    }

    private fun handle(p: Purchase, quiet: Boolean) {
        if (PRODUCT !in p.products) return
        when (p.purchaseState) {
            Purchase.PurchaseState.PURCHASED -> {
                store.supporter = true
                if (!p.isAcknowledged) {
                    client.acknowledgePurchase(AcknowledgePurchaseParams.newBuilder().setPurchaseToken(p.purchaseToken).build()) {}
                }
                if (!quiet) ui { host.showBanner("Thank you for supporting Yansi! Extra accent colours are unlocked.", false) }
            }
            Purchase.PurchaseState.PENDING -> if (!quiet) ui {
                host.showBanner("Payment pending. Supporter unlocks as soon as Google Play confirms it.", false)
            }
            else -> {}
        }
    }

    fun close() { client.endConnection() }
}
