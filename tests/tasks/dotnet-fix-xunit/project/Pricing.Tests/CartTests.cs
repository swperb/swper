using Pricing;

namespace Pricing.Tests;

public class CartTests
{
    [Fact]
    public void EmptyCartCostsNothing() => Assert.Equal(0m, new Cart().Total);

    [Fact]
    public void SubtotalCountsQuantity()
    {
        var cart = new Cart();
        cart.Add("pen", 1.50m, 4);
        cart.Add("pad", 3.00m);
        Assert.Equal(9.00m, cart.Subtotal);
    }

    [Fact]
    public void NoDiscountUnder100()
    {
        var cart = new Cart();
        cart.Add("lamp", 99.99m);
        Assert.Equal(99.99m, cart.Total);
    }

    [Fact]
    public void TenPercentOffAtExactly100()
    {
        var cart = new Cart();
        cart.Add("chair", 50m, 2);
        Assert.Equal(90.00m, cart.Total);
    }

    [Fact]
    public void RejectsZeroQuantity() => Assert.Throws<ArgumentOutOfRangeException>(() => new Cart().Add("x", 1m, 0));
}
