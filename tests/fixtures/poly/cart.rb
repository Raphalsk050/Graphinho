require 'json'
require_relative 'lib/item'

module Shop
  # A shopping cart.
  class Cart < Base::Model
    attr_reader :items, :total
    LIMIT = 5

    def initialize(owner)
      @owner = owner
    end

    def add(item)
      validate(item)
      @items << Item.new(item)
      Shop::Log.info("x")
    end

    def self.build
      new(nil)
    end
  end
end

describe Shop::Cart do
  it 'adds items' do
    Shop::Cart.build.add(1)
  end
end
