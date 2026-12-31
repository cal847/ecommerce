// Converts amounts from the API to Kssh, since they are stored as cents
export function formatKsh(cents: number): string {
    const whole = cents % 100 === 0;
    const n = new Intl.NumberFormat("en-KE",{
        minimumFractionDigits: whole ? 0 : 2,
        maximumFractionDigits: 2,
    }).format(cents / 100);
    return `Ksh ${n}`;
}

// Converts prices from client to cents
export function toCents(shillings: number): number {
    return Math.round(shillings * 100);
}