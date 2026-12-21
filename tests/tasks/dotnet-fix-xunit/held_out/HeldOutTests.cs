using Pricing;

namespace Pricing.Tests;

public class HeldOutTests
{
    [Fact]
    public void QuantityCountsTowardTheDiscount()
    {
        var cart = new Cart();
        cart.Add("cup", 12.50m, 8);
        Assert.Equal(100.00m, cart.Subtotal);
        Assert.Equal(90.00m, cart.Total);
    }

    [Fact]
    public void JustUnderTheLineHasNoDiscount()
    {
        var cart = new Cart();
        cart.Add("a", 33.33m, 3);
        Assert.Equal(99.99m, cart.Total);
    }

    [Fact]
    public void RoundsToCents()
    {
        var cart = new Cart();
        cart.Add("b", 111.11m);
        Assert.Equal(100.00m, cart.Total);
    }
}
