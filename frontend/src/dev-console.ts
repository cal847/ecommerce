// Development only: exposes the API modules on `window` so you can call them from the browser console.
import * as auth from "./api/auth/auth";
import * as cart from "./api/cart/cart";
import * as catalogue from "./api/catalogue/catalogue";
import * as adminCatalogue from "./api/admin/catalogue";
import * as settings from "./api/settings";
import * as rider from "./api/rider/rider";
import * as adminUsers from "./api/admin/users";
import * as adminDeliveries from "./api/admin/deliveries";
import * as adminAnalytics from "./api/admin/analytics";
import * as adminSettings from "./api/admin/settings";
import * as adminOrders from "./api/admin/orders";
import * as adminPayments from "./api/admin/payments";

Object.assign(window, { auth, cart, catalogue, adminCatalogue, settings, rider, adminUsers, adminDeliveries, adminAnalytics, adminSettings, adminOrders, adminPayments });
console.info("[dev] API modules on window:", ["auth", "cart", "catalogue", "adminCatalogue", "settings", "rider", "adminUsers", "adminDeliveries", "adminSettings", "adminAnalytics", "adminOrders", "adminPayments"].join(", "));